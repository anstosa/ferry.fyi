"""Run the TypeScript notification sender with disposable PostgreSQL and TLS."""

import runpy
import shutil
import subprocess
import tempfile
from pathlib import Path


ROOT = Path(__file__).resolve().parents[2]
RUNTIME = ROOT / "rust" / "runtime"


def defer_schema_setup(_dsn: str) -> None:
    """Let the Node child qualify and migrate its own database."""


def main() -> None:
    """Run the existing fixture setup and launch Node with a minimal environment."""
    node = shutil.which("node")
    if node is None:
        raise RuntimeError("Node 24 is required for the TypeScript HTTPS fixture")
    database = runpy.run_path(str(RUNTIME / "feature_smoke.py"))["database"]
    certificates = runpy.run_path(str(RUNTIME / "pg_tls_smoke.py"))["certificates"]
    with tempfile.TemporaryDirectory(prefix="ferry-ts-notification-") as scratch:
        folder = Path(scratch)
        certificates(folder, "DNS:fcm.googleapis.com,DNS:oauth2.googleapis.com")
        with database(
            image_tag="postgres:16-bookworm", prepare=defer_schema_setup
        ) as (_, dsn):
            result = subprocess.run(
                [node, "tests/server/notification-provider-https.cjs", folder],
                cwd=ROOT,
                env={"LC_ALL": "C", "NOTIFICATION_API_FIXTURE_URL": dsn},
                check=False,
                timeout=45,
            )
    raise SystemExit(result.returncode)


if __name__ == "__main__":
    main()
