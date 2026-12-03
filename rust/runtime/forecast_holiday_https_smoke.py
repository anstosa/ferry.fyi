"""Verify the Nager holiday source through the fixed, verified loopback HTTPS boundary."""

import runpy
import ssl
import subprocess
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent


def check(binary: Path) -> None:
    """Prove only the Washington/public projections survive and failures cannot widen scope."""
    fixture = runpy.run_path(str(HERE / "openai_camera_pipeline_smoke.py"))
    certificates = runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"]
    paths = []

    class Nager(fixture["Fixture"]):
        """Return a deterministic holiday response without contacting Nager."""

        def do_GET(self) -> None:
            """Check exact authority and fixed US resource selection."""
            assert self.headers["Host"] == "date.nager.at"
            assert self.headers["Accept"] == "application/json"
            paths.append(self.path)
            if self.path == "/api/v3/PublicHolidays/2027/US":
                self.send_response(429)
                self.send_header("Content-Length", "0")
                self.send_header("Connection", "close")
                self.end_headers()
                return
            assert self.path == "/api/v3/PublicHolidays/2026/US"
            self.json(
                [
                    {
                        "date": "2026-07-03",
                        "name": "Independence Day",
                        "global": True,
                        "types": ["Public"],
                    },
                    {
                        "date": "2026-08-01",
                        "name": "Washington Fixture",
                        "global": False,
                        "counties": ["US-WA"],
                        "types": ["Public"],
                    },
                    {
                        "date": "2026-08-02",
                        "name": "Oregon Fixture",
                        "global": False,
                        "counties": ["US-OR"],
                        "types": ["Public"],
                    },
                    {
                        "date": "2026-08-03",
                        "name": "Non Public Fixture",
                        "global": True,
                        "types": ["Bank"],
                    },
                ]
            )

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-holiday-tls-"
    ) as scratch:
        folder = Path(scratch)
        certificates(folder, "DNS:date.nager.at")
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(folder / "server.crt", folder / "server.key")
        with fixture["server"](Nager, context) as port:
            subprocess.run(
                [binary, "--verify-disposable-forecast-holidays"],
                env={
                    "LC_ALL": "C",
                    "FERRY_LOCAL_NAGER_FIXTURE_ENDPOINT": f"127.0.0.1:{port}",
                    "FERRY_LOCAL_NAGER_FIXTURE_CA": str(folder / "ca.crt"),
                },
                timeout=12,
                check=True,
            )
    assert paths == ["/api/v3/PublicHolidays/2026/US", "/api/v3/PublicHolidays/2027/US"]
    print(
        "Forecast holidays: fixed Nager TLS path, observed/fixed Washington dates, status and scope fence passed"
    )
