"""Compare the actual Node and Rust forecast worker bodies on one disposable dataset."""

import argparse
import contextlib
import hashlib
import json
import math
import os
import runpy
import select
import shutil
import ssl
import statistics
import subprocess
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
WARMUP_PAIRS = 8
MEASURED_PAIRS = 30
SQL = """
INSERT INTO "Crossings"
    ("arrivalId", "departureId", "departureTime", "departureDelta",
     "driveUpCapacity", "reservableCapacity", "totalCapacity",
     "hasDriveUp", "hasReservations", "isCancelled", "vesselId",
     "vesselName", "capacityReportUpdatedAt",
     "capacityReportingStartedAt", "createdAt", "updatedAt")
SELECT arrival, departure, sailing, NULL, 24 + (week * 11 + slot * 7) % 61,
       4 + (week * 3 + slot) % 9, 100, true, true, false,
       'fixture-vessel', 'Fixture', sailing - 1800, sailing - 7200, now(), now()
FROM (VALUES (5,14,0),(14,5,1),(1,10,2),(10,1,3)) AS routes(departure, arrival, route)
CROSS JOIN generate_series(0, 11) AS slot
CROSS JOIN generate_series(1, 104) AS week
CROSS JOIN LATERAL (SELECT 1794920400 + slot*5400 + route*600 - week*604800 AS sailing) AS clocks;
ANALYZE "Crossings";
"""


@contextlib.contextmanager
def worker(command: list[str], env: dict[str, str]):
    """Start one isolated worker and retain bounded pipe and process custody."""
    with subprocess.Popen(
        command,
        cwd=ROOT,
        env=env,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        text=True,
    ) as process:
        try:
            assert receive(process) == "ready"
            yield process
            assert process.stdin is not None
            process.stdin.close()
            if process.wait(timeout=10) != 0:
                raise RuntimeError("forecast worker failed at shutdown")
        finally:
            # failed benchmark comparisons leave no workers or database clients alive
            if process.poll() is None:
                process.kill()
                process.wait(timeout=10)


def receive(process: subprocess.Popen) -> str:
    """Read one complete terminal receipt without allowing an empty protocol hang."""
    assert process.stdout is not None
    if not select.select([process.stdout], [], [], 30)[0]:
        raise TimeoutError("forecast worker did not finish")
    line = process.stdout.readline()
    if not line:
        raise RuntimeError("forecast worker exited before its receipt")
    return line.rstrip("\n")


def sample(process: subprocess.Popen) -> dict:
    """Ask the warm worker to run one batch and return its measured result."""
    assert process.stdin is not None
    process.stdin.write("run\n")
    process.stdin.flush()
    return json.loads(receive(process))


def parity(node: list, rust: list) -> None:
    """Require every slot and forecast field to agree except binary64 roundoff."""
    assert len(node) == len(rust) == 4
    for route, (left, right) in enumerate(zip(node, rust, strict=True)):
        assert len(left) == len(right) == 12
        for slot, (expected, actual) in enumerate(zip(left, right, strict=True)):
            assert expected.keys() == actual.keys(), (route, slot, expected, actual)
            for field, value in expected.items():
                other = actual[field]
                if (
                    field == "fullProbability"
                    and value is not None
                    and other is not None
                ):
                    assert math.isclose(value, other, rel_tol=1e-10, abs_tol=1e-12), (
                        route,
                        slot,
                        field,
                        value,
                        other,
                    )
                else:
                    assert value == other, (route, slot, field, value, other)


def summarize(values: list[float]) -> dict[str, float]:
    """Give empirical endpoints and dispersion without extrapolating p99."""
    ordered = sorted(values)
    q1, _, q3 = statistics.quantiles(ordered, n=4, method="inclusive")
    return {
        "min_ms": ordered[0],
        "median_ms": statistics.median(ordered),
        "p95_ms": ordered[math.ceil(0.95 * len(ordered)) - 1],
        "max_ms": ordered[-1],
        "iqr_ms": q3 - q1,
    }


def run(binary: Path) -> dict:
    """Time alternating paired forecast batches on the same marked PostgreSQL instance."""
    node = shutil.which("node")
    if node is None:
        raise RuntimeError("Node runtime is required")
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    schema = runpy.run_path(str(HERE / "schema_smoke.py"))
    tls = runpy.run_path(str(HERE / "openai_camera_pipeline_smoke.py"))
    certificates = runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"]
    environment = {
        "LC_ALL": "C",
        "TZ": "America/Los_Angeles",
        "NODE_ENV": "test",
        "TS_NODE_PROJECT": str(ROOT / "server" / "tsconfig.json"),
        "LOG_LEVEL": "error",
        "FORECAST_DEMAND_SHOCK_MODE": "shadow",
        "FORECAST_CAPACITY_REPORTING_GATE": "on",
    }

    class Holidays(tls["Fixture"]):
        """Return only the inert public holiday document."""

        def do_GET(self) -> None:
            """Validate the fixed authority and year path."""
            assert self.headers["Host"] == "date.nager.at"
            assert self.path in {
                f"/api/v3/PublicHolidays/{year}/US" for year in (2024, 2025, 2026)
            }
            self.json([])

    with (
        tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-forecast-tls-"
        ) as temp,
        fixture["database"](
            image_tag="postgres:16-bookworm", prepare=schema["migrate"]
        ) as (container, dsn),
    ):
        directory = Path(temp)
        certificates(directory, "DNS:date.nager.at")
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(directory / "server.crt", directory / "server.key")
        fixture["sql"](container, SQL)
        assert fixture["sql"](container, 'SELECT COUNT(*) FROM "Crossings";') == "4992"

        with (
            tls["server"](Holidays, context) as port,
            worker(
                [
                    node,
                    "scripts/register-esbuild.js",
                    str(HERE / "forecast_benchmark_node.cjs"),
                ],
                {**environment, "DATABASE_URL": dsn},
            ) as node_worker,
            worker(
                [str(binary), "--benchmark-disposable-forecast-worker"],
                {
                    **environment,
                    "FERRY_LOCAL_DATABASE_URL": dsn,
                    "FERRY_LOCAL_NAGER_FIXTURE_ENDPOINT": f"127.0.0.1:{port}",
                    "FERRY_LOCAL_NAGER_FIXTURE_CA": str(directory / "ca.crt"),
                },
            ) as rust_worker,
        ):
            node_ms: list[float] = []
            rust_ms: list[float] = []
            digest = None
            # alternate order to reduce drift from database warming or thermal changes
            for index in range(WARMUP_PAIRS + MEASURED_PAIRS):
                if index % 2:
                    rust, js = sample(rust_worker), sample(node_worker)
                else:
                    js, rust = sample(node_worker), sample(rust_worker)
                parity(js["forecasts"], rust["forecasts"])
                current = hashlib.sha256(
                    json.dumps(
                        js["forecasts"], sort_keys=True, separators=(",", ":")
                    ).encode()
                ).hexdigest()
                if digest is None:
                    digest = current
                assert current == digest, "forecast result changed between samples"
                if index >= WARMUP_PAIRS:
                    node_ms.append(js["ms"])
                    rust_ms.append(rust["ms"])
    with binary.open("rb") as artifact:
        return {
            "measurement": "warm production forecast worker body with PostgreSQL",
            "excluded": "process launch, Node Worker creation, provider network, scheduler and CDN",
            "mode": "shadow",
            "arch": os.uname().machine,
            "history_rows": 4992,
            "batch_sailings": 48,
            "directed_routes": 4,
            "warmup_pairs": WARMUP_PAIRS,
            "measured_pairs": MEASURED_PAIRS,
            "parity_sha256": digest,
            "rust_binary_sha256": hashlib.file_digest(artifact, "sha256").hexdigest(),
            "node": summarize(node_ms),
            "rust": summarize(rust_ms),
            "paired_node_minus_rust_ms": summarize(
                [js - rust for js, rust in zip(node_ms, rust_ms, strict=True)]
            ),
        }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, help="optimized native binary")
    args = parser.parse_args()
    print(json.dumps(run(args.binary.resolve(strict=True)), indent=2, sort_keys=True))
