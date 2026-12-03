"""Keep operation telemetry bound to admitted output and free of request data."""

import http.client
import json
import re
import select
import signal
import subprocess
from pathlib import Path

MANIFEST = (
    Path(__file__).resolve().parents[1] / "src/contract/generated_backend_operations.rs"
)
REQUEST_ONLY = "fixture-query-must-not-be-logged"


def check(binary: Path) -> None:
    """Collect both GET and HEAD under their exact shared operation identity."""
    authority = re.search(
        r'BACKEND_OPERATIONS_MANIFEST_VERSION: &str =\s*"([^"]+)";',
        MANIFEST.read_text(),
    )
    assert authority is not None
    with subprocess.Popen(
        [binary, "127.0.0.1:0"],
        env={"LC_ALL": "C", "FERRY_LOCAL_OPERATION_TELEMETRY": "1"},
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    ) as server:
        try:
            assert server.stdout is not None
            assert select.select([server.stdout], [], [], 4)[0]
            address = server.stdout.readline().strip()
            assert address.startswith("listening 127.0.0.1:")
            port = int(address.rsplit(":", 1)[1])
            connection = http.client.HTTPConnection("127.0.0.1", port, timeout=3)
            try:
                # the request query is intentionally absent from any emitted record
                for method in ("GET", "HEAD"):
                    connection.request(
                        method,
                        f"/api/terminals/bulletins/freshness?q={REQUEST_ONLY}",
                        headers={"User-Agent": REQUEST_ONLY},
                    )
                    result = connection.getresponse()
                    assert result.status == 200
                    assert bool(result.read()) == (method == "GET")

                # incomplete authenticated routes never record a successful owner response
                connection.request("GET", "/api/features/me")
                result = connection.getresponse()
                assert result.status == 503
                result.read()
            finally:
                connection.close()
            server.send_signal(signal.SIGTERM)
            _, stderr = server.communicate(timeout=5)
            assert server.returncode == 0
            assert REQUEST_ONLY not in stderr
            assert [json.loads(line) for line in stderr.splitlines()] == [
                {
                    "event": "route_response_planned",
                    "operation_manifest_version": authority[1],
                    "operation_id": "getBulletinFreshness",
                    "status": 200,
                    "count": 2,
                }
            ]
        finally:
            # a failed parity assertion never leaves the endpoint alive
            if server.poll() is None:
                server.kill()
                server.wait(timeout=5)
    print(
        "Operation telemetry smoke: manifest-tagged GET/HEAD aggregates, no request data"
    )
