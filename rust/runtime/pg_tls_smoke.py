"""Check Rust and Node PostgreSQL TLS behavior against one disposable server."""

import runpy
import shutil
import subprocess
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent


def certificates(folder: Path, alternative_name: str = "IP:127.0.0.1") -> None:
    """Create an isolated CA and an IP-bound leaf; no key persists after the check."""
    openssl = shutil.which("openssl")
    if not openssl:
        raise RuntimeError("OpenSSL is required for the disposable TLS fixture")
    for name in ("ca", "other"):
        subprocess.run(
            [
                openssl,
                "req",
                "-x509",
                "-newkey",
                "rsa:2048",
                "-noenc",
                "-sha256",
                "-subj",
                f"/CN=fixture-{name}",
                "-days",
                "1",
                "-keyout",
                f"{name}.key",
                "-out",
                f"{name}.crt",
                "-addext",
                "basicConstraints=critical,CA:TRUE",
                "-addext",
                "keyUsage=critical,keyCertSign,cRLSign",
                "-addext",
                "subjectKeyIdentifier=hash",
            ],
            cwd=folder,
            capture_output=True,
            timeout=6,
            check=True,
        )
    subprocess.run(
        [
            openssl,
            "req",
            "-new",
            "-newkey",
            "rsa:2048",
            "-noenc",
            "-sha256",
            "-subj",
            "/CN=fixture-postgres",
            "-keyout",
            "server.key",
            "-out",
            "server.csr",
        ],
        cwd=folder,
        capture_output=True,
        timeout=6,
        check=True,
    )
    (folder / "server.ext").write_text(
        "basicConstraints=critical,CA:FALSE\n"
        "keyUsage=critical,digitalSignature,keyEncipherment\n"
        "subjectKeyIdentifier=hash\n"
        "authorityKeyIdentifier=keyid,issuer\n"
        f"extendedKeyUsage=serverAuth\nsubjectAltName={alternative_name}\n"
    )
    subprocess.run(
        [
            openssl,
            "x509",
            "-req",
            "-in",
            "server.csr",
            "-CA",
            "ca.crt",
            "-CAkey",
            "ca.key",
            "-CAcreateserial",
            "-days",
            "1",
            "-sha256",
            "-extfile",
            "server.ext",
            "-out",
            "server.crt",
        ],
        cwd=folder,
        capture_output=True,
        timeout=6,
        check=True,
    )


def enable_tls(fixture: dict, container: str, folder: Path) -> None:
    """Install the fixture leaf in PostgreSQL's private tmpfs, then reload TLS."""
    for name in ("server.crt", "server.key"):
        fixture["docker"](
            "exec",
            "-i",
            "--user",
            "postgres",
            container,
            "sh",
            "-ec",
            'umask 077; cat > "$PGDATA/$1"',
            "tls-fixture",
            name,
            sql=(folder / name).read_text(),
        )
    fixture["sql"](container, "ALTER SYSTEM SET ssl = 'on';")
    assert fixture["sql"](container, "SELECT pg_reload_conf();") == "t"
    deadline = time.monotonic() + 4
    # distinguish a completed server reload from the signal acknowledgement
    while fixture["sql"](container, "SHOW ssl;") != "on":
        assert time.monotonic() < deadline, "fixture TLS reload failed"
        time.sleep(0.05)


def node_compatibility(dsn: str) -> None:
    """Verify the source Node TLS settings against the same untrusted fixture leaf."""
    node = shutil.which("node")
    if not node:
        raise RuntimeError("Node is required for PostgreSQL TLS comparison")
    script = """
const { Client } = require('pg');
const db = new Client({
  connectionString: process.env.FERRY_TLS_FIXTURE_DSN,
  ssl: { require: true, rejectUnauthorized: false },
});
(async () => {
  await db.connect();
  try {
    const result = await db.query('SELECT ssl FROM pg_stat_ssl WHERE pid=pg_backend_pid()');
    if (result.rows[0]?.ssl !== true) process.exitCode = 1;
  } finally {
    await db.end();
  }
})().catch(() => { process.exitCode = 1; });
"""
    subprocess.run(
        [node, "-e", script],
        cwd=HERE.parents[1],
        env={"LC_ALL": "C", "FERRY_TLS_FIXTURE_DSN": dsn.split("?", 1)[0]},
        timeout=5,
        check=True,
    )


def check(binary: Path) -> None:
    """Prove no plaintext fallback, verified trust, and explicit Node compatibility."""
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    compatibility = {"FERRY_LOCAL_PG_NODE_TLS": "1"}
    with (
        tempfile.TemporaryDirectory(dir="/dev/shm", prefix="ferry-pg-tls-") as scratch,
        fixture["database"]() as (container, dsn),
    ):
        folder = Path(scratch)
        certificates(folder)
        # verify one plain CancelRequest against this exact disposable database
        subprocess.run(
            [binary, "--verify-disposable-pg-cancel"],
            env={"LC_ALL": "C", "FERRY_LOCAL_DATABASE_URL": dsn},
            check=True,
            timeout=7,
        )
        tls_dsn = (
            dsn.replace("sslmode=disable", "sslmode=require")
            + "&application_name=rust-tls-fixture"
        )
        with fixture["application"](
            binary, tls_dsn, False, tls_options=compatibility
        ) as port:
            assert fixture["request"](port, "GET", "/readyz")[0] == 503
        enable_tls(fixture, container, folder)
        node_compatibility(tls_dsn)

        wrong = {"FERRY_LOCAL_PG_CA": str(folder / "other.crt")}
        with fixture["application"](binary, tls_dsn, False, tls_options=wrong) as port:
            assert fixture["request"](port, "GET", "/readyz")[0] == 503
            assert fixture["request"](port, "GET", "/healthz")[0] == 200

        verified = {"FERRY_LOCAL_PG_CA": str(folder / "ca.crt")}
        # cancellation also uses the original verified TLS configuration
        subprocess.run(
            [binary, "--verify-disposable-pg-cancel"],
            env={"LC_ALL": "C", "FERRY_LOCAL_DATABASE_URL": tls_dsn, **verified},
            check=True,
            timeout=7,
        )
        for options in (verified, compatibility):
            with fixture["application"](
                binary, tls_dsn, True, tls_options=options
            ) as port:
                assert fixture["request"](port, "GET", "/readyz")[0] == 200
                assert fixture["flags"](port)["leaderboardsEnabled"] is False
                observed = fixture["sql"](
                    container,
                    """
                    SELECT count(*), bool_and(s.ssl) FROM pg_stat_ssl s
                    JOIN pg_stat_activity a ON a.pid = s.pid
                    WHERE a.application_name = 'rust-tls-fixture';
                """,
                )
                # the readiness connection and both feature transactions use TLS
                assert observed == "3|t", observed
    print(
        "Disposable PostgreSQL TLS: no downgrade, verified CA, untrusted CA refusal, "
        "Node compatibility, SQL, and plain/TLS cancellation passed"
    )
