"""Build a disposable production release and exercise the Rust-to-Node SSR socket."""

import contextlib
import http.client
import json
import os
import runpy
import select
import shutil
import signal
import ssl
import subprocess
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def build_release(scratch: Path, node: Path) -> Path:
    """Create an actual Vite release without inheriting application credentials."""
    dist = scratch / "dist"
    env = {
        # public, synthetic browser configuration for the deferred application phase
        "AUTH0_DOMAIN": "renderer-fixture.invalid",
        "AUTH0_CLIENT_ID": "renderer-fixture",
        "AUTH0_CLIENT_AUDIENCE": "https://renderer-fixture.invalid/api",
        "AUTH0_CLIENT_REDIRECT": "https://ferry.fyi/callback",
        "BASE_URL": "https://ferry.fyi",
        "HOME": str(Path.home()),
        "LC_ALL": "C",
        "NODE_ENV": "production",
        "PATH": str(node.parent) + ":/usr/bin:/bin",
        "TMPDIR": str(scratch),
    }
    for config, out in (
        ("server/vite.config.ts", "server"),
        ("server/vite.renderer.config.ts", "server"),
        ("client/vite.ssr.config.ts", "ssr"),
        ("client/vite.config.ts", "client"),
    ):
        result = subprocess.run(
            [
                node,
                "node_modules/vite/bin/vite.js",
                "build",
                "--config",
                config,
                "--outDir",
                str(dist / out),
            ],
            cwd=ROOT,
            env=env,
            capture_output=True,
            timeout=75,
            check=False,
        )
        assert result.returncode == 0, (config, result.stderr.decode(errors="replace"))
    # the production artifact script checks independent direct and framed rendering
    (scratch / "scripts").mkdir()
    smoke = scratch / "scripts/smoke-ssr-artifacts.mjs"
    shutil.copyfile(ROOT / "scripts" / smoke.name, smoke)
    subprocess.run([node, smoke], cwd=scratch, env=env, timeout=20, check=True)
    return dist


def environment(dist: Path, node: Path) -> dict[str, str]:
    """Bind the runtime to exactly the disposable release and no database or provider."""
    return {
        "LC_ALL": "C",
        # an inherited node option would prevent the child from starting if not cleared
        "NODE_OPTIONS": "--invalid-renderer-fixture-option",
        "FERRY_LOCAL_RENDERER_RELEASE_ROOT": str(dist),
        "FERRY_LOCAL_RENDERER_NODE": str(node),
    }


def tls_environment(folder: Path) -> dict[str, str]:
    """Issue a disposable CA and use the real local HTTPS production rules."""
    folder.mkdir()
    runpy.run_path(str(Path(__file__).with_name("pg_tls_smoke.py")))["certificates"](
        folder, "IP:127.0.0.1,DNS:ferry.fyi"
    )
    return {
        "FERRY_LOCAL_HTTPS_CERT": str(folder / "server.crt"),
        "FERRY_LOCAL_HTTPS_KEY": str(folder / "server.key"),
        "FERRY_LOCAL_PRODUCTION_HTTP": "1",
    }


@contextlib.contextmanager
def listener(binary: Path, env: dict[str, str], sentinel_fd: int):
    """Wait until both the renderer and the listener are bound, then guarantee cleanup."""
    with subprocess.Popen(
        [binary, "127.0.0.1:0"],
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        pass_fds=(sentinel_fd,),
    ) as process:
        try:
            assert process.stdout is not None
            assert select.select([process.stdout], [], [], 8)[0]
            address = process.stdout.readline().strip()
            assert address.startswith("listening 127.0.0.1:"), (
                address,
                process.stderr.read() if not address else None,
            )
            yield int(address.rsplit(":", 1)[1]), process.pid
            process.send_signal(signal.SIGTERM)
            assert process.wait(timeout=10) == 0, process.stderr.read()
        finally:
            # let the owned renderer cleanup run even if the HTTP assertion failed
            if process.poll() is None:
                process.send_signal(signal.SIGTERM)
                try:
                    process.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=4)


def renderer_pids(owner: int) -> set[int]:
    """Inspect only children created by the fixture server across its Tokio threads."""
    children = set()
    for thread in (Path("/proc") / str(owner) / "task").iterdir():
        try:
            children.update(
                int(pid) for pid in (thread / "children").read_text().split()
            )
        except FileNotFoundError:
            # workers can finish between the directory and the owned task lookup
            continue
    return children


def renderer_descriptors(child: int) -> list[Path]:
    """Read the owned child's current file sockets without following their targets."""
    descriptors = []
    for file in (Path("/proc") / str(child) / "fd").iterdir():
        try:
            descriptors.append(Path(os.readlink(file)))
        except FileNotFoundError:
            # closing an unrelated Node descriptor during observation is harmless
            continue
    return descriptors


def check(binary: Path, *, check_home: bool = False) -> None:
    """Exercise real fixed SSR, release integrity, HTTP caching, and graceful retirement."""
    found = shutil.which("node")
    if found is None:
        raise RuntimeError("Node is required for the disposable renderer fixture")
    node = Path(found).resolve()
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-render-release-"
    ) as temp:
        built = build_release(Path(temp), node)
        stage = runpy.run_path(str(Path(__file__).with_name("candidate_package.py")))[
            "stage"
        ]
        # a malicious public output alias may not copy private files into the package
        injected = built / "client/fixture-unsafe-link"
        injected.symlink_to(built / "server/renderer-process.mjs")
        rejected_package = Path(temp) / "rejected-runtime"
        try:
            stage(binary, built, rejected_package)
        except ValueError:
            assert not rejected_package.exists()
        else:
            raise AssertionError("package builder accepted a public symlink")
        finally:
            injected.unlink()
        package = Path(temp) / "runtime"
        receipt = stage(binary, built, package)
        dist = package / "dist"
        # run both Rust HTTP and the real renderer from the dependency-free staging tree
        binary = package / "bin/ferry-server"
        assert {path.name for path in (dist / "server").iterdir()} == {
            "renderer-process.json",
            "renderer-process.mjs",
        }
        assert not (package / "node_modules").exists()
        print("Native Rust + renderer package:", json.dumps(receipt, sort_keys=True))
        tls = Path(temp) / "tls"
        tls_config = tls_environment(tls)
        env = environment(dist, node) | tls_config
        ca = tls / "ca.crt"
        context = ssl.create_default_context(cafile=str(ca))
        private = Path(temp) / "private-descriptor"
        private.write_text("fixture descriptor")
        concurrency = runpy.run_path(
            str(Path(__file__).with_name("renderer_concurrency_smoke.py"))
        )
        fixed_paths, dynamic_paths = concurrency["canonical_corpus"](node, Path(temp))
        fixed_receipt = concurrency["fixed_check"](
            binary,
            node,
            Path(temp),
            dist,
            tls_config,
            ca,
            listener,
            fixed_paths,
        )
        # retain the fixed red receipt until the seeded case can run in the combined lane
        if not check_home:
            concurrency["assert_green"](
                "fixed-distinct-cold", fixed_receipt, exchanges=8
            )
        # prove the source-backed failure separately before the ordinary parity smoke
        if check_home:
            concurrency["dynamic_check"](
                binary,
                node,
                Path(temp),
                dist,
                tls_config,
                ca,
                listener,
                dynamic_paths,
            )
            concurrency["assert_green"](
                "fixed-distinct-cold", fixed_receipt, exchanges=8
            )
        with (
            private.open("rb") as sentinel,
            listener(binary, env, sentinel.fileno()) as (port, owner),
            contextlib.closing(
                http.client.HTTPSConnection(
                    "127.0.0.1", port, timeout=8, context=context
                )
            ) as conn,
        ):
            (first_child,) = renderer_pids(owner)
            # only stdio and Node's own descriptors may survive the launch
            assert private not in renderer_descriptors(first_child)
            headers = {"Host": "ferry.fyi"}
            conn.request("GET", "/about", headers=headers)
            result = conn.getresponse()
            html = result.read()
            assert result.status == 200, (result.status, html[:100])
            assert b"A ferry schedule and tracker for the greater Seattle area." in html
            assert (
                b"ferry-fyi-public-ssr-snapshot" in html
                and b'"routeId":"about"' in html
            )
            etag = result.getheader("ETag")
            assert etag and result.getheader("Cache-Control") == "no-store"

            conn.request("HEAD", "/about", headers=headers)
            result = conn.getresponse()
            assert result.status == 200 and result.read() == b""
            assert result.getheader("ETag") == etag
            assert result.getheader("Content-Length") == str(len(html))

            conn.request("GET", "/about", headers={**headers, "If-None-Match": etag})
            result = conn.getresponse()
            assert result.status == 304 and result.read() == b""

            conn.request("GET", "/index.html", headers=headers)
            result = conn.getresponse()
            assert result.status == 301 and result.getheader("Location") == "/"
            result.read()

            # a source-selected neutral 404 never reflects the original route or query
            unknown = (
                "/opaque-404-fixture/one/two/three/four/five/six?q=opaque-query-fixture"
            )
            conn.request("GET", unknown, headers=headers)
            result = conn.getresponse()
            document = result.read()
            assert result.status == 404
            assert b'"routeId":"unknown-public-path"' in document
            assert b'"canonicalPath":"/404"' in document
            assert (
                b"opaque-404-fixture" not in document
                and b"opaque-query-fixture" not in document
            )
            assert result.getheader("Cache-Control") == "no-store"
            assert result.getheader("X-Robots-Tag").startswith("noindex")

            conn.request("HEAD", unknown, headers=headers)
            result = conn.getresponse()
            assert result.status == 404 and result.read() == b""
            assert int(result.getheader("Content-Length")) > 0

            # reconnect after the browser phase can outlast the HTTP idle deadline
            conn.close()
            # render and hydrate the actual served bundle in a real local browser
            subprocess.run(
                [
                    node,
                    Path(__file__).with_name("renderer_browser_smoke.mjs"),
                    str(port),
                    ca,
                ],
                env={"HOME": str(Path.home()), "LC_ALL": "C"},
                timeout=25,
                check=True,
            )

            # an unconnected service snapshot cannot be mistaken for a fixed editorial page
            conn.request("GET", "/", headers=headers)
            result = conn.getresponse()
            assert result.status == 503 and result.read() == b""
            # account and OAuth callback renders are neutral and never include callback parameters
            for path in ("/account", "/callback?code=private-callback-fixture"):
                conn.request("GET", path, headers=headers)
                result = conn.getresponse()
                private_html = result.read()
                assert result.status == 200 and private_html
                assert result.getheader("X-Robots-Tag").startswith("noindex")
                assert b"private-callback-fixture" not in private_html
                assert b"ferry-fyi-public-ssr-snapshot" not in private_html
            conn.request("GET", "/feedback", headers=headers)
            result = conn.getresponse()
            assert result.status == 301 and result.getheader("Location") == "/support"
            result.read()
            # force loss only on this child via a PID-stable descriptor
            held = os.pidfd_open(first_child)
            try:
                signal.pidfd_send_signal(held, signal.SIGKILL)
            finally:
                os.close(held)
            conn.request("GET", "/privacy", headers=headers)
            result = conn.getresponse()
            assert result.status == 503 and result.getheader("Retry-After") == "30"
            assert b"ferry-fyi-public-ssr-snapshot" not in result.read()
            deadline = time.monotonic() + 6
            # the actor, not a client retry, starts the bounded replacement
            while not (renderer_pids(owner) - {first_child}):
                assert time.monotonic() < deadline, (
                    "renderer did not replace the lost child"
                )
                time.sleep(0.04)
            # readiness can trail process creation, so wait only for the fixed HTTP result
            while True:
                conn.request("GET", "/privacy", headers=headers)
                result = conn.getresponse()
                document = result.read()
                if result.status == 200:
                    break
                assert result.status == 503 and time.monotonic() < deadline
                time.sleep(0.04)
            assert b'"routeId":"privacy"' in document

        # exercise the tunnel's exact authority without enabling live credentials
        check_development_host(binary, env, context, private)

        # exercise dynamic Home only together with the disposable SQL suite
        if check_home:
            home_smoke = runpy.run_path(
                str(Path(__file__).with_name("home_ssr_smoke.py"))
            )
            home_smoke["check"](binary, node, Path(temp), env, ca, listener)
            rankings = runpy.run_path(
                str(Path(__file__).with_name("leaderboard_ssr_smoke.py"))
            )
            rankings["check"](binary, node, Path(temp), env, ca, listener)

        receipt_file = dist / "server/renderer-process.json"
        changed = json.loads(receipt_file.read_bytes())
        changed["processSha256"] = "0" * 64
        receipt_file.write_text(json.dumps(changed))
        rejected = subprocess.run(
            [binary, "127.0.0.1:0"],
            env=env,
            capture_output=True,
            timeout=6,
            check=False,
        )
        assert rejected.returncode != 0 and not rejected.stdout
        assert b"invalid local renderer release" in rejected.stderr
    print(
        "Rust SSR socket smoke: real AppRoot, cache/HEAD/304, descriptor closure, fallback/restart, and shutdown passed"
    )


def check_development_host(
    binary: Path, env: dict, context: ssl.SSLContext, private: Path
) -> None:
    """Render the HTTPS development host while rejecting the production host."""
    development = env.copy()
    development.pop("FERRY_LOCAL_PRODUCTION_HTTP", None)
    development["FERRY_LOCAL_ENABLE_DEVELOPMENT_HOST"] = "1"
    with (
        private.open("rb") as sentinel,
        listener(binary, development, sentinel.fileno()) as (port, _owner),
        contextlib.closing(
            http.client.HTTPSConnection("127.0.0.1", port, timeout=8, context=context)
        ) as conn,
    ):
        conn.request("GET", "/about", headers={"Host": "dev.ferry.fyi"})
        response = conn.getresponse()
        assert response.status == 200 and b'"routeId":"about"' in response.read()
        conn.request("GET", "/about", headers={"Host": "ferry.fyi"})
        wrong_host = conn.getresponse()
        assert wrong_host.status != 200
        wrong_host.read()
