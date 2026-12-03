"""Exercise the local-only development alert actor through the real HTTP boundary."""

import contextlib
import http.client
import json
import select
import signal
import subprocess
from pathlib import Path


@contextlib.contextmanager
def listener(binary: Path, *, enabled: bool):
    """Run one isolated development listener with an optional alert capability."""
    environment = {"LC_ALL": "C"}
    # only this exact explicit flag may install the local alert actor
    if enabled:
        environment["FERRY_LOCAL_ENABLE_DEVELOPMENT_ALERT_FIXTURE"] = "1"
    with subprocess.Popen(
        [binary, "127.0.0.1:0"],
        env=environment,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    ) as process:
        try:
            assert process.stdout is not None
            assert select.select([process.stdout], [], [], 5)[0]
            announcement = process.stdout.readline().strip()
            assert announcement.startswith("listening 127.0.0.1:"), announcement
            yield int(announcement.rsplit(":", 1)[1])
            process.send_signal(signal.SIGTERM)
            assert process.wait(timeout=7) == 0
        finally:
            # no local alert actor may survive a failed fixture assertion
            if process.poll() is None:
                process.kill()
                process.wait(timeout=4)


def request(
    port: int,
    method: str,
    target: str,
    payload: object | bytes | None = None,
) -> tuple[int, bytes, dict[str, str]]:
    """Send one fully buffered local request without credentials or external effects."""
    client = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
    headers: dict[str, str] = {}
    body = payload
    # JSON objects use the same common application parser as the source route
    if payload is not None and not isinstance(payload, bytes):
        body = json.dumps(payload, separators=(",", ":")).encode()
        headers["Content-Type"] = "application/json"
    elif isinstance(payload, bytes):
        headers["Content-Type"] = "application/json"
    try:
        client.request(method, target, body=body, headers=headers)
        response = client.getresponse()
        return (
            response.status,
            response.read(),
            {key.lower(): value for key, value in response.getheaders()},
        )
    finally:
        client.close()


def check(binary: Path) -> None:
    """Prove the explicit gate, create-only cache, native normalization, and clean shutdown."""
    first = {
        "bodyHTML": "<p>Fixture &amp; <strong>details</strong></p>",
        "date": 1_795_550_410,
        "terminalId": "14",
        "title": "MUK/CLI - Alert - Terminal closure",
        "url": "/14/alerts?mode=fixture#note",
    }
    with listener(binary, enabled=False) as port:
        disabled = request(port, "POST", "/api/debug/alert", first)
        assert disabled[0] == 503 and not disabled[1]

    with listener(binary, enabled=True) as port:
        wrong_method = request(port, "GET", "/api/debug/alert")
        assert wrong_method[0] == 404

        malformed = request(port, "POST", "/api/debug/alert", b"{")
        assert malformed[0] == 400
        assert json.loads(malformed[1])["body"]["error"] == "invalid_request"

        created = request(port, "POST", "/api/debug/alert", first)
        assert created[0] == 200, created[:2]
        created_document = json.loads(created[1])
        assert created_document["body"] == {
            "bodyHTML": first["bodyHTML"],
            "bodyText": "Fixture & details",
            "date": first["date"],
            "level": "high",
            "routePrefix": "MUK/CLI",
            "terminalId": "14",
            "title": "Terminal closure",
            "url": "/mukilteo/alerts?mode=fixture#note",
        }
        assert created[2]["cache-control"] == "no-store"
        assert created[2]["cdn-cache-control"] == "no-store"
        assert created[2]["surrogate-control"] == "no-store"
        assert created[2]["content-type"].startswith("application/json")

        changed = dict(
            first,
            bodyHTML="<p>must not replace the cached model</p>",
            bodyText="must not replace the cached model",
            url="https://elsewhere.invalid/14/alerts",
        )
        repeated = request(port, "POST", "/api/debug/alert", changed)
        assert repeated[0] == 200
        assert json.loads(repeated[1])["body"] == created_document["body"]

        second = dict(
            first,
            date=1_795_550_411,
            bodyHTML="<p>Second model</p>",
            bodyText="Second model",
            url="https://ferry.fyi/14/alerts",
        )
        distinct = request(port, "POST", "/api/debug/alert", second)
        assert distinct[0] == 200
        assert json.loads(distinct[1])["body"]["url"] == (
            "https://ferry.fyi/mukilteo/alerts"
        )

    print(
        "Development alert HTTP smoke: explicit local gate, isolated create-only cache, "
        "native normalization, disabled notifications, and shutdown passed"
    )


if __name__ == "__main__":
    raise SystemExit("import development_alert_http_smoke.py and call check(binary)")
