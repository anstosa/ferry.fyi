#!/usr/bin/env python3
"""Build the linked Rust server offline in private scratch, then launch or smoke it."""

import argparse
import hashlib
import json
import os
import re
import runpy
import shutil
import signal
import subprocess
import tempfile
from pathlib import Path

DIRECTORY = Path(__file__).resolve().parent
CHECKER = DIRECTORY.parent / "src/supporter_source_library_check.py"
TIMEZONE_HORIZON = DIRECTORY / "timezone_build_horizon.py"
PACIFIC_TRANSITIONS = DIRECTORY.parent / "src/ssr/refresh_window_transitions.rs"
RUST_RELEASE = "1.97.1"


def benchmark_operation_manifest() -> str:
    """Require the same generated operation version on both sides of the comparison."""
    pattern = (
        r'BACKEND_OPERATIONS_MANIFEST_VERSION(?:\s*:\s*&str)?\s*=\s*"(p2-[0-9a-f]{64})"'
    )
    root = DIRECTORY.parents[1]
    versions = [
        re.findall(pattern, (root / path).read_text())
        for path in (
            "shared/contracts/backendOperations.ts",
            "rust/src/contract/generated_backend_operations.rs",
        )
    ]
    # Reject benchmark receipts if the current route manifest drifted across languages.
    if versions[0] != versions[1] or len(versions[0]) != 1:
        raise RuntimeError("benchmark operation manifest does not match")
    return versions[0][0]


def compiler(toolchain: Path) -> Path:
    """Require the exact native host compiler on either Linux architecture."""
    default = toolchain / "rustc"
    # preserve the reviewed install path while permitting a native ARM64 host
    path = default if default.is_file() else shutil.which("rustc")
    if path is None:
        raise RuntimeError("rustc is not installed")
    rustc = Path(path).absolute()
    facts = subprocess.run(
        [rustc, "--version", "--verbose"],
        env={"HOME": str(Path.home()), "PATH": "/usr/bin:/bin", "LC_ALL": "C"},
        capture_output=True,
        check=True,
        text=True,
        timeout=5,
    ).stdout.splitlines()
    architecture = os.uname().machine
    # cross builds and another compiler release are not native validation evidence
    if (
        f"release: {RUST_RELEASE}" not in facts
        or f"host: {architecture}-unknown-linux-gnu" not in facts
    ):
        raise RuntimeError(f"expected native Linux rustc {RUST_RELEASE}")
    return rustc


def build(scratch: Path, *, tests: bool = False, optimized: bool = False) -> Path:
    """Link the audited Rust application graph to the locked physical transport."""
    # select checked-in rules or a trusted scratch continuation
    transition_source = runpy.run_path(str(TIMEZONE_HORIZON))[
        "prepare_build_transition_source"
    ](scratch / "timezone" / "refresh_window_transitions.rs")
    graph = runpy.run_path(str(CHECKER))
    application_source = graph["SOURCE"]
    source_remap = ()
    # compile a private source copy when the trusted continuation extends the table
    if transition_source != PACIFIC_TRANSITIONS:
        copy_root = scratch / "application-source"
        rust_copy = copy_root / "rust"
        source_copy = rust_copy / "src"
        shutil.copytree(application_source.parent, source_copy)
        shutil.copytree(DIRECTORY.parent / "spikes", rust_copy / "spikes")
        shutil.copyfile(
            transition_source, source_copy / "ssr/refresh_window_transitions.rs"
        )
        application_source = source_copy / application_source.name
        # remove random scratch paths from the generated build input identity
        source_remap = (
            "--remap-path-prefix",
            f"{copy_root}=/ferry-generated-source",
        )
    rustc = compiler(graph["RUST"])
    optimization = "3" if optimized else "0"
    dep_args = graph["compile_internal_source_libraries"](
        scratch / "application", optimization, compiler=rustc
    )
    library = scratch / "application/libferry_application.rlib"
    graph["run"](
        rustc,
        "--edition=2024",
        "--crate-name=ferry_application",
        "--crate-type=rlib",
        "-Dwarnings",
        "-C",
        f"opt-level={optimization}",
        *source_remap,
        application_source,
        *dep_args,
        "-o",
        library,
    )
    cargo = shutil.which("cargo")
    # use the installed pinned toolchain and the existing unauthenticated local cache
    if cargo is None:
        raise RuntimeError("Cargo is not installed")
    env = {
        "HOME": str(Path.home()),
        "PATH": "/usr/bin:/bin",
        "RUSTC": str(rustc),
        "LC_ALL": "C",
        "CARGO_TARGET_DIR": str(scratch / "target"),
        "CARGO_NET_OFFLINE": "true",
        "CARGO_PROFILE_DEV_DEBUG": "0",
        "CARGO_INCREMENTAL": "0",
    }
    subprocess.run(
        [
            cargo,
            "rustc",
            "--manifest-path",
            str(DIRECTORY / "Cargo.toml"),
            "--bin",
            "ferry-local-server",
            "--offline",
            "--locked",
            *(("--release",) if optimized else ()),
            "--",
            *(("--test",) if tests else ()),
            "-Dwarnings",
            "-L",
            f"dependency={library.parent}",
            "--extern",
            f"ferry_application={library}",
        ],
        cwd=scratch,
        env=env,
        check=True,
    )
    return (
        scratch
        / "target"
        / ("release" if optimized else "debug")
        / "ferry-local-server"
    )


def run_benchmarks(binary: Path, *, cold: bool, postgres: bool, ssr: bool) -> None:
    """Time parity-gated workloads on the exact binary supplied by the caller."""
    manifest = benchmark_operation_manifest()
    benchmark = runpy.run_path(str(DIRECTORY / "read_benchmark.py"))
    # keep the in-memory and database workloads separate
    for enabled, name in ((cold, "run"), (postgres, "run_postgres")):
        if enabled:
            result = benchmark[name](binary, warmups=20, samples=200)
            result["runtime_profile"] = (
                "native optimized Rust; current Node owner harness"
            )
            result["operation_manifest_version"] = manifest
            print(json.dumps(result, indent=2, sort_keys=True))
    # the SSR workload also measures the retained Node renderer process
    if ssr:
        benchmark = runpy.run_path(str(DIRECTORY / "ssr_benchmark.py"))
        result = benchmark["run"](binary, warmups=20, samples=200)
        result["runtime_profile"] = "native optimized Rust plus Node renderer"
        result["operation_manifest_version"] = manifest
        print(json.dumps(result, indent=2, sort_keys=True))


def release_receipt(binary: Path) -> None:
    """Identify the single optimized artifact before isolated verification begins."""
    with binary.open("rb") as artifact:
        digest = hashlib.file_digest(artifact, "sha256").hexdigest()
    print(
        json.dumps(
            {
                "profile": "release",
                "native_arch": os.uname().machine,
                "rust_release": RUST_RELEASE,
                "binary_sha256": digest,
                "qualification": "isolated candidate; not traffic cutover",
            },
            sort_keys=True,
        )
    )


def main() -> None:
    """Keep build output in tmpfs and remove it when the direct command exits."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--check-postgres", action="store_true")
    parser.add_argument("--check-renderer", action="store_true")
    parser.add_argument("--check-provider", action="store_true")
    parser.add_argument("--check-camera", action="store_true")
    parser.add_argument("--check-unit", action="store_true")
    parser.add_argument(
        "--retest-optimized",
        action="store_true",
        help="run all isolated socket, renderer, schema and cadence checks before benchmarks on one release binary",
    )
    parser.add_argument("--require-arch", choices=("x86_64", "aarch64"))
    parser.add_argument("--benchmark-cold-read", action="store_true")
    parser.add_argument("--benchmark-postgres-reads", action="store_true")
    parser.add_argument("--benchmark-ssr", action="store_true")
    parser.add_argument("address", nargs="?", default="127.0.0.1:0")
    args = parser.parse_args()
    # reject mismatched validation hosts before allocating build scratch
    if args.require_arch is not None and args.require_arch != os.uname().machine:
        parser.error(f"requires a native {args.require_arch} Linux host")
    # use an optimized candidate for the controlled comparison, not for test-mode receipts
    if args.benchmark_cold_read or args.benchmark_postgres_reads or args.benchmark_ssr:
        if (
            args.check
            or args.check_unit
            or args.check_postgres
            or args.check_renderer
            or args.check_provider
            or args.check_camera
        ):
            parser.error("benchmarks run separately from the smoke checks")
        if args.retest_optimized:
            parser.error("--retest-optimized already includes all three benchmarks")
        with tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-benchmark-"
        ) as temp:
            binary = build(Path(temp), optimized=True)
            run_benchmarks(
                binary,
                cold=args.benchmark_cold_read,
                postgres=args.benchmark_postgres_reads,
                ssr=args.benchmark_ssr,
            )
        return
    # the linked unit test binary does not open sockets as the server entrypoint
    if args.check_unit:
        if (
            args.check
            or args.check_postgres
            or args.check_renderer
            or args.check_provider
            or args.check_camera
            or args.retest_optimized
        ):
            parser.error("--check-unit runs separately from the socket checks")
        with tempfile.TemporaryDirectory(dir="/dev/shm", prefix="ferry-unit-") as temp:
            test_binary = build(Path(temp), tests=True)
            subprocess.run([test_binary], env={"LC_ALL": "C"}, check=True, timeout=15)
        return
    with tempfile.TemporaryDirectory(dir="/dev/shm", prefix="ferry-server-") as temp:
        binary = build(Path(temp), optimized=args.retest_optimized)
        # qualify and measure the same bytes without rebuilding between phases
        if args.retest_optimized:
            release_receipt(binary)
            args.check_postgres = args.check_renderer = True
            args.check_provider = args.check_camera = True
        # a check uses ephemeral loopback sockets and exits without a lingering service
        if (
            args.check
            or args.check_postgres
            or args.check_renderer
            or args.check_provider
            or args.check_camera
        ):
            smoke = runpy.run_path(str(DIRECTORY / "smoke.py"))
            smoke["check"](binary)
            database_smoke = runpy.run_path(str(DIRECTORY / "db_smoke.py"))
            database_smoke["check"](binary)
            asset_smoke = runpy.run_path(str(DIRECTORY / "asset_smoke.py"))
            asset_smoke["check"](binary)
            telemetry_smoke = runpy.run_path(
                str(DIRECTORY / "operation_telemetry_smoke.py")
            )
            telemetry_smoke["check"](binary)
            subprocess.run(
                [binary, "--verify-disposable-forecast-compute"],
                env={"LC_ALL": "C"},
                check=True,
                timeout=10,
            )
            print(
                "Native forecast compute: typed schedule, bounded admission, and retirement passed"
            )
            if args.check_renderer:
                renderer_smoke = runpy.run_path(str(DIRECTORY / "renderer_smoke.py"))
                renderer_smoke["check"](binary, check_home=args.check_postgres)
            if args.check_provider:
                wsf_smoke = runpy.run_path(str(DIRECTORY / "wsf_provider_smoke.py"))
                wsf_smoke["check"](binary)
                weather_smoke = runpy.run_path(str(DIRECTORY / "open_meteo_smoke.py"))
                weather_smoke["check"](binary)
                nws_smoke = runpy.run_path(str(DIRECTORY / "nws_http_smoke.py"))
                nws_smoke["check"](binary)
                tide_smoke = runpy.run_path(str(DIRECTORY / "noaa_tide_smoke.py"))
                tide_smoke["check"](binary)
                places_smoke = runpy.run_path(str(DIRECTORY / "google_places_smoke.py"))
                places_smoke["check"](binary)
                camera_transport = runpy.run_path(
                    str(DIRECTORY / "openai_camera_https_smoke.py")
                )
                camera_transport["check"](binary)
                auth0_smoke = runpy.run_path(str(DIRECTORY / "auth0_fixture_smoke.py"))
                auth0_smoke["check"](binary)
                dpop_smoke = runpy.run_path(str(DIRECTORY / "dpop_smoke.py"))
                dpop_smoke["check"](binary)
                ota_smoke = runpy.run_path(
                    str(DIRECTORY / "ota_release_index_smoke.py")
                )
                ota_smoke["check"](binary)
                webhook_smoke = runpy.run_path(
                    str(DIRECTORY / "revenuecat_signature_smoke.py")
                )
                webhook_smoke["check"](binary)
            if args.check_camera:
                camera_smoke = runpy.run_path(str(DIRECTORY / "camera_line_smoke.py"))
                camera_smoke["check"](binary)
                camera_frames = runpy.run_path(str(DIRECTORY / "camera_frame_smoke.py"))
                camera_frames["check"](binary)
            if args.check_postgres:
                admission_smoke = runpy.run_path(
                    str(DIRECTORY / "passive_admission_smoke.py")
                )
                admission_smoke["check"](binary)
                operation_leases = runpy.run_path(
                    str(DIRECTORY / "operation_lease_sql_smoke.py")
                )
                operation_leases["check"](binary)
                feature_smoke = runpy.run_path(str(DIRECTORY / "feature_smoke.py"))
                feature_smoke["check"](binary)
                revocation_smoke = runpy.run_path(
                    str(DIRECTORY / "revocation_smoke.py")
                )
                revocation_smoke["check"](binary)
                webhook_inbox = runpy.run_path(
                    str(DIRECTORY / "revenuecat_inbox_smoke.py")
                )
                webhook_inbox["check"](binary)
                runpy.run_path(str(DIRECTORY / "ticket_email_smoke.py"))["check"](binary)
                webhook_http = runpy.run_path(
                    str(DIRECTORY / "revenuecat_http_smoke.py")
                )
                webhook_http["check"](binary)
                tide_store = runpy.run_path(
                    str(DIRECTORY / "tide_forecast_sql_smoke.py")
                )
                tide_store["check"](binary)
                weather_store = runpy.run_path(
                    str(DIRECTORY / "weather_forecast_sql_smoke.py")
                )
                weather_store["check"](binary)
                usage_store = runpy.run_path(
                    str(DIRECTORY / "google_usage_sql_smoke.py")
                )
                usage_store["check"](binary)
                # exercise the same accounting with real fixture HTTPS when both are selected
                if args.check_provider:
                    # exercise anonymous and account-bound notification operations through HTTP
                    runpy.run_path(str(DIRECTORY / "notification_http_smoke.py"))["check"](binary)
                    runpy.run_path(str(DIRECTORY / "forecast_holiday_https_smoke.py"))[
                        "check"
                    ](binary)
                    # run the admitted compute path through migrated sql and holiday tls
                    runpy.run_path(str(DIRECTORY / "active_forecast_smoke.py"))[
                        "check"
                    ](binary)
                    auth_guard = runpy.run_path(str(DIRECTORY / "auth_guard_smoke.py"))
                    auth_guard["check"](binary)
                    feature_auth = runpy.run_path(
                        str(DIRECTORY / "feature_auth_http_smoke.py")
                    )
                    feature_auth["check"](binary)
                    # exercise the shipped private owners through signed tokens and real SQL
                    for module in ("account_http_smoke.py", "admin_http_smoke.py"):
                        runpy.run_path(str(DIRECTORY / module))["check"](binary)
                    # prove the optional-auth Wave2Go owner through fixed TLS and account SQL
                    runpy.run_path(str(DIRECTORY / "ticket_http_smoke.py"))["check"](
                        binary
                    )
                    runpy.run_path(
                        str(DIRECTORY / "foreground_leaderboard_http_smoke.py")
                    )["check"](binary)
                    runpy.run_path(
                        str(DIRECTORY / "automatic_enrollment_http_smoke.py")
                    )["check"](binary)
                    # prove authenticated Auth0 account migration through fixed local TLS
                    ios_migration = runpy.run_path(
                        str(DIRECTORY / "ios_migration_http_smoke.py")
                    )
                    ios_migration["check"](binary)
                    # prove production-shaped RevenueCat effects without external traffic
                    revenuecat_production = runpy.run_path(
                        str(DIRECTORY / "revenuecat_production_smoke.py")
                    )
                    revenuecat_production["check"](binary)
                    scheduler = runpy.run_path(
                        str(DIRECTORY / "scheduler_runtime_smoke.py")
                    )
                    scheduler["check"](binary)
                    runpy.run_path(str(DIRECTORY / "live_scheduler_smoke.py"))["check"](
                        binary
                    )
                    runpy.run_path(str(DIRECTORY / "wsf_notification_smoke.py"))[
                        "check"
                    ](binary)
                    places_smoke["check_accounted"](binary)
                    runpy.run_path(str(DIRECTORY / "google_routes_http_smoke.py"))[
                        "check"
                    ](binary)
                    runpy.run_path(str(DIRECTORY / "google_monitoring_smoke.py"))[
                        "check"
                    ](binary)
                    runpy.run_path(str(DIRECTORY / "demand_event_smoke.py"))["check"](
                        binary
                    )
                    runpy.run_path(str(DIRECTORY / "public_ads_http_smoke.py"))[
                        "check"
                    ](binary)
                    paid_places = runpy.run_path(
                        str(DIRECTORY / "paid_places_http_smoke.py")
                    )
                    paid_places["check"](binary)
                    runpy.run_path(str(DIRECTORY / "fare_http_smoke.py"))["check"](
                        binary
                    )
                    runpy.run_path(str(DIRECTORY / "openai_camera_pipeline_smoke.py"))[
                        "check"
                    ](binary)
                    runpy.run_path(str(DIRECTORY / "camera_line_transport_smoke.py"))[
                        "check"
                    ](binary)
                    runpy.run_path(str(DIRECTORY / "camera_crop_http_smoke.py"))[
                        "check"
                    ](binary)
                    runpy.run_path(str(DIRECTORY / "camera_diagnostic_http_smoke.py"))[
                        "check"
                    ](binary)
                    runpy.run_path(str(DIRECTORY / "camera_debug_detect_smoke.py"))[
                        "check"
                    ](binary)
                    runpy.run_path(str(DIRECTORY / "development_alert_http_smoke.py"))[
                        "check"
                    ](binary)
                    tide_smoke["check_job"](binary)
                    weather_smoke["check_job"](binary)
                content_smoke = runpy.run_path(str(DIRECTORY / "content_smoke.py"))
                content_smoke["check"](binary)
                terminal_smoke = runpy.run_path(str(DIRECTORY / "terminal_smoke.py"))
                terminal_smoke["check"](binary)
                history_sql = runpy.run_path(
                    str(DIRECTORY / "historical_schedule_smoke.py")
                )
                history_sql["check"](binary)
                history_http = runpy.run_path(
                    str(DIRECTORY / "historical_http_smoke.py")
                )
                history_http["check"](binary)
                runpy.run_path(str(DIRECTORY / "native_http_smoke.py"))["check"](binary)
                leaderboard_smoke = runpy.run_path(
                    str(DIRECTORY / "public_leaderboard_smoke.py")
                )
                leaderboard_smoke["check"](binary)
                tls_smoke = runpy.run_path(str(DIRECTORY / "pg_tls_smoke.py"))
                tls_smoke["check"](binary)
                http_tls_smoke = runpy.run_path(str(DIRECTORY / "http_tls_smoke.py"))
                http_tls_smoke["check"](binary)
            # only a green full isolated suite can produce the retained release measurements
            if args.retest_optimized:
                production_database = runpy.run_path(
                    str(DIRECTORY / "production_pg_tls_smoke.py")
                )
                production_database["check"](binary)
                runpy.run_path(str(DIRECTORY / "schema_smoke.py"))["check"]()
                runpy.run_path(str(DIRECTORY / "boot_cadence_smoke.py"))["check"]()
                run_benchmarks(binary, cold=True, postgres=True, ssr=True)
        else:
            runtime_env = {"LC_ALL": "C"}
            # never inherit the production DATABASE_URL or unrelated credentials
            for name in (
                "FERRY_LOCAL_DATABASE_URL",
                "FERRY_LOCAL_ENABLE_FEATURES",
                "FERRY_LOCAL_ENABLE_FEATURE_AUTH_FIXTURE",
                "FERRY_LOCAL_ENABLE_ACCOUNT_FIXTURE",
                "FERRY_LOCAL_ENABLE_FOREGROUND_LEADERBOARD_FIXTURE",
                "FERRY_LOCAL_ENABLE_CAMERA_CROP",
                "FERRY_LOCAL_ENABLE_DEVELOPMENT_ALERT_FIXTURE",
                "FERRY_LOCAL_ENABLE_CAMERA_OWNER",
                "FERRY_LOCAL_ENABLE_DEVELOPMENT_HOST",
                "FERRY_LOCAL_ENABLE_SCHEDULER",
                "FERRY_LOCAL_CAMERA_EDITOR_FIXTURE_ROOT",
                "FERRY_LOCAL_CAMERA_DEBUG_DETECT_FIXTURE",
                "FERRY_LOCAL_ENABLE_WAVE2GO_FIXTURE",
                "FERRY_LOCAL_WAVE2GO_FIXTURE_ENDPOINT",
                "FERRY_LOCAL_WAVE2GO_FIXTURE_CA",
                "FERRY_LOCAL_CAMERA_CROP_FIXTURE_PREPARE",
                "FERRY_LOCAL_CAMERA_AI_STORE",
                "FERRY_LOCAL_CAMERA_AI_FIXTURE_ENDPOINT",
                "FERRY_LOCAL_CAMERA_AI_FIXTURE_CA",
                "FERRY_LOCAL_ENABLE_ADS_FIXTURE",
                "FERRY_LOCAL_ENABLE_ADMIN_FIXTURE",
                "FERRY_LOCAL_ENABLE_ADMIN",
                "FERRY_LOCAL_ENABLE_INTEGRATIONS",
                "FERRY_LOCAL_ENABLE_TICKET_EMAIL",
                "FERRY_LOCAL_FIREBASE_FIXTURE_ENDPOINT",
                "FERRY_LOCAL_FIREBASE_FIXTURE_CA",
                "FERRY_LOCAL_ENABLE_NATIVE_FIXTURE",
                "FERRY_LOCAL_AUTH0_FIXTURE_ENDPOINT",
                "FERRY_LOCAL_AUTH0_FIXTURE_CA",
                "FERRY_LOCAL_ENABLE_PUBLIC_LEADERBOARD",
                "FERRY_LOCAL_ENABLE_CONTENT",
                "FERRY_LOCAL_ENABLE_WSF_SEED",
                "FERRY_LOCAL_ENABLE_HISTORICAL_SCHEDULE",
                "FERRY_LOCAL_ENABLE_CAMERA_LINE_READ",
                "FERRY_LOCAL_ENABLE_CAMERA_FRAME_READ",
                "FERRY_LOCAL_CAMERA_FRAME_FIXTURE",
                "FERRY_LOCAL_CAMERA_FRAME_FIXTURE_ENDPOINT",
                "FERRY_LOCAL_CAMERA_FRAME_FIXTURE_CA",
                "FERRY_LOCAL_OTA_S3_FIXTURE_ENDPOINT",
                "FERRY_LOCAL_OTA_S3_FIXTURE_CA",
                "FERRY_LOCAL_OTA_RELEASES_URL",
                "FERRY_LOCAL_ENABLE_REVENUECAT_SANDBOX_FIXTURE",
                "FERRY_LOCAL_ENABLE_PAID_PLACES_FIXTURE",
                "FERRY_LOCAL_ENABLE_PAID_ROUTES_FIXTURE",
                "FERRY_LOCAL_ENABLE_FARES_FIXTURE",
                "FERRY_LOCAL_ENABLE_FARES",
                "FERRY_LOCAL_WSF_FARE_FIXTURE_ENDPOINT",
                "FERRY_LOCAL_WSF_FARE_FIXTURE_CA",
                "FERRY_LOCAL_GOOGLE_PLACES_FIXTURE_ENDPOINT",
                "FERRY_LOCAL_GOOGLE_PLACES_FIXTURE_CA",
                "FERRY_LOCAL_GOOGLE_ROUTES_FIXTURE_ENDPOINT",
                "FERRY_LOCAL_GOOGLE_ROUTES_FIXTURE_CA",
                "FERRY_LOCAL_OPERATION_TELEMETRY",
                "FERRY_LOCAL_PG_CA",
                "FERRY_LOCAL_PG_NODE_TLS",
                "FERRY_LOCAL_PRODUCTION_HTTP",
                "FERRY_LOCAL_HTTPS_CERT",
                "FERRY_LOCAL_HTTPS_KEY",
                "FERRY_LOCAL_ASSET_ROOT",
                "FERRY_LOCAL_RENDERER_RELEASE_ROOT",
                "FERRY_LOCAL_RENDERER_NODE",
                "FERRY_LOCAL_SSR_HOME_NO_ADS",
                "FERRY_LOCAL_SSR_LEADERBOARDS",
            ):
                if name in os.environ:
                    runtime_env[name] = os.environ[name]
            # never expose real credentials to a disposable issuer or provider harness
            if any(
                runtime_env.get(flag) == "1"
                for flag in (
                    "FERRY_LOCAL_ENABLE_CAMERA_OWNER",
                    "FERRY_LOCAL_ENABLE_ADMIN",
                    "FERRY_LOCAL_ENABLE_INTEGRATIONS",
                    "FERRY_LOCAL_ENABLE_TICKET_EMAIL",
                )
            ):
                for name in (
                    "AUTH0_DOMAIN",
                    "AUTH0_CLIENT_AUDIENCE",
                    "AUTH0_SERVER_ID",
                    "AUTH0_SERVER_SECRET",
                    "AUTH0_SERVER_AUDIENCE",
                ):
                    if name in os.environ:
                        runtime_env[name] = os.environ[name]
            # camera keys belong only to the explicitly enabled camera tooling
            # forward mail authority only to its explicit development owner
            if runtime_env.get("FERRY_LOCAL_ENABLE_TICKET_EMAIL") == "1":
                for name in (
                    "TICKET_EMAIL_RECEIVE_ENABLED",
                    "TICKET_EMAIL_PROCESS_ENABLED",
                    "TICKET_EMAIL_SCHEDULER_ACK",
                    "TICKET_EMAIL_INGRESS_SECRET",
                    "TICKET_EMAIL_REPLAY_SECRET",
                    "TICKET_EMAIL_CLASSIFIER",
                    "TICKET_EMAIL_PDF_URL",
                ):
                    if name in os.environ:
                        runtime_env[name] = os.environ[name]
            # standalone uploads share the same fixed private parser
            if runtime_env.get("FERRY_LOCAL_ENABLE_DEVELOPMENT_HOST") == "1":
                for name in ("TICKET_EMAIL_PDF_URL", "TICKET_PDF_UPLOAD_ENABLED", "TICKET_PDF_UPLOAD_URL"):
                    if name in os.environ:
                        runtime_env[name] = os.environ[name]
            if runtime_env.get("FERRY_LOCAL_ENABLE_CAMERA_OWNER") == "1":
                for name in (
                    "OPENAI_CAMERA_ENABLED",
                    "OPENAI_CAMERA_API_KEY",
                    "OPENAI_CAMERA_MODEL",
                    "OPENAI_CAMERA_IMAGE_DETAIL",
                    "OPENAI_CAMERA_PREPROCESSOR_ENDPOINT",
                    "FERRY_DETECTOR_URL",
                    "CAR_DETECTION_ENDPOINT",
                ):
                    if name in os.environ:
                        runtime_env[name] = os.environ[name]
            # enable only the configured and budgeted local paid providers
            if runtime_env.get("FERRY_LOCAL_ENABLE_INTEGRATIONS") == "1":
                for name in (
                    "GOOGLE_PLACES_ENABLED",
                    "GOOGLE_PLACES_API_KEY",
                    "GOOGLE_ROUTES_ENABLED",
                    "GOOGLE_ROUTES_API_KEY",
                    "API_PAID_PROVIDER_LIMIT",
                    "AD_MEASUREMENT_ENABLED",
                    "FIREBASE_PROJECT_ID",
                    "FIREBASE_SERVICE_ACCOUNT",
                    "REVENUECAT_PROJECT_ID",
                    "REVENUECAT_V2_SECRET_API_KEY",
                    "REVENUECAT_SANDBOX_WEBHOOK_AUTHORIZATION",
                    "REVENUECAT_SANDBOX_WEBHOOK_HMAC_SECRET",
                ):
                    if name in os.environ:
                        runtime_env[name] = os.environ[name]
            # forward the existing WSF key only to opted-in development data owners
            if any(
                runtime_env.get(flag) == "1"
                for flag in ("FERRY_LOCAL_ENABLE_SCHEDULER", "FERRY_LOCAL_ENABLE_FARES")
            ):
                for name in ("WSDOT_API_KEY", "WSF_TIMEOUT_MS"):
                    if name in os.environ:
                        runtime_env[name] = os.environ[name]
            process = subprocess.Popen([binary, args.address], env=runtime_env)
            try:
                code = process.wait()
            except KeyboardInterrupt:
                # relay an interrupt sent only to the launcher
                if process.poll() is None:
                    process.send_signal(signal.SIGINT)
                code = process.wait(timeout=5)
            finally:
                # never leave a listener running after scratch cleanup
                if process.poll() is None:
                    process.kill()
                    process.wait()
            raise SystemExit(code)


if __name__ == "__main__":
    main()
