"""Exercise the real renderer and fixed launcher with only synthetic fixtures."""

import http.client
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

import pdf_service
from render_contract import CONTENT_TYPE
from test_render_pdf import BARCODE, LINK, QR, TICKET, decoded, synthetic_pdf

ROOT = Path(__file__).resolve().parent


class DeadlineTest(unittest.TestCase):
    # a stalled socket cannot restart its absolute receive budget
    def test_expired_reader_refuses_body_bytes(self):
        connection = Mock()
        with (
            pdf_service.DeadlineReader(connection, time.monotonic() - 1) as reader,
            self.assertRaises(TimeoutError),
        ):
            reader.readinto(bytearray(1))
        connection.recv_into.assert_not_called()

    # no child should start after the caller's work deadline
    def test_expired_deadline_prevents_launch(self):
        with patch.object(pdf_service.subprocess, "run") as launch:
            result = pdf_service.run_child(None, None, 1, 50, time.monotonic() - 1)
        self.assertEqual(result, 503)
        launch.assert_not_called()

    # an incomplete child response is retryable rather than successful
    def test_deadline_or_bad_protocol_is_temporary(self):
        with (
            pdf_service.scratch() as source,
            pdf_service.scratch() as output,
            patch.object(pdf_service.subprocess, "run") as launch,
        ):
            launch.side_effect = subprocess.TimeoutExpired("synthetic child", 1)
            deadline = time.monotonic() + 1
            self.assertEqual(
                pdf_service.run_child(source, output, 1, 50, deadline), 503
            )
            launch.side_effect = None
            launch.return_value.returncode = 0
            output.write(b"x" * 20)
            self.assertEqual(
                pdf_service.run_child(source, output, 1, 50, deadline), 503
            )


@unittest.skipUnless(
    sys.platform == "linux" and shutil.which("cc"), "requires native linux compiler"
)
class LauncherTest(unittest.TestCase):
    # compile the real fixed launcher with test-only executable paths
    def compile(self, directory, script):
        launcher = Path(directory) / "confine"
        subprocess.run(
            [
                "cc",
                "-std=c17",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-O2",
                f'-DPYTHON_BIN="{sys.executable}"',
                f'-DRENDER_SCRIPT="{script}"',
                str(ROOT / "confine.c"),
                "-o",
                str(launcher),
            ],
            check=True,
        )
        return str(launcher)

    # establish resource isolation without a remote endpoint or private data
    def test_launcher_policy(self):
        with tempfile.TemporaryDirectory() as directory:
            probe = Path(directory) / "probe.py"
            probe.write_text(
                "import errno, os, resource, socket, sys\n"
                "assert 'TEST_PRIVATE_VALUE' not in os.environ\n"
                "assert resource.getrlimit(resource.RLIMIT_AS) == (536870912,) * 2\n"
                "assert resource.getrlimit(resource.RLIMIT_FSIZE) == (102567,) * 2\n"
                "assert resource.getrlimit(resource.RLIMIT_CPU) == (8,) * 2\n"
                "assert resource.getrlimit(resource.RLIMIT_NOFILE) == (32,) * 2\n"
                "assert resource.getrlimit(resource.RLIMIT_CORE) == (0,) * 2\n"
                "# the existing script stays readable\n"
                "with open(__file__, 'rb') as source:\n"
                "    assert source.read(6) == b'import'\n"
                "# block network and write opens rather than relying on the fixture filesystem\n"
                "for action in (socket.socket, lambda: open(sys.argv[1], 'wb')):\n"
                "    try:\n"
                "        action()\n"
                "    except OSError as err:\n"
                "        assert err.errno == errno.EPERM\n"
                "    else:\n"
                "        raise AssertionError('unexpected capability')\n"
            )
            launcher = self.compile(directory, probe)
            unwanted = Path(directory) / "unwanted"
            subprocess.run(
                [launcher, str(unwanted), "1", "1"],
                env={"TEST_PRIVATE_VALUE": "synthetic"},
                check=True,
                timeout=5,
            )
            self.assertFalse(unwanted.exists())

    # run the private wire contract through the real isolated process
    def test_render_http(self):
        with tempfile.TemporaryDirectory() as directory:
            launcher = self.compile(directory, ROOT / "render_pdf.py")
            with (
                patch.object(pdf_service, "LAUNCHER", launcher),
                pdf_service.RenderServer(
                    ("127.0.0.1", 0), pdf_service.RenderHandler
                ) as server,
            ):
                thread = threading.Thread(target=server.serve_forever, daemon=True)
                thread.start()
                try:
                    data = synthetic_pdf()
                    headers = {
                        "Content-Type": "application/pdf",
                        "X-Ferry-Ticket-Pdf-Max-Pages": "2",
                        "X-Ferry-Ticket-Pdf-Max-Codes": "50",
                        "X-Ferry-Ticket-Pdf-Timeout-Ms": "15000",
                    }
                    # exercise complete decodes and classified rejections over the same route
                    for path, raw, budget, status in (
                        ("/decode-v1", data, headers, 200),
                        ("/parse", data, headers, 410),
                        ("/render-v1", data, headers, 410),
                        ("/decode-v1", b"not a PDF", headers, 422),
                        (
                            "/decode-v1",
                            data,
                            {**headers, "X-Ferry-Ticket-Pdf-Max-Pages": "1"},
                            422,
                        ),
                        (
                            "/decode-v1",
                            data,
                            {**headers, "X-Ferry-Ticket-Pdf-Max-Codes": "51"},
                            422,
                        ),
                        ("/decode-v1", data, {"Content-Type": "application/pdf"}, 400),
                    ):
                        with self.subTest(path=path, status=status):
                            client = http.client.HTTPConnection(
                                "127.0.0.1", server.server_port, timeout=5
                            )
                            try:
                                client.request("POST", path, raw, budget)
                                response = client.getresponse()
                                payload = response.read()
                                self.assertEqual(response.status, status)
                                # assert ordered codes only on a completed response
                                if status == 200:
                                    self.assertEqual(
                                        response.headers["Content-Type"], CONTENT_TYPE
                                    )
                                    self.assertEqual(
                                        decoded(payload),
                                        (2, [(BARCODE, TICKET), (QR, LINK)], False),
                                    )
                                else:
                                    self.assertEqual(payload, b"")
                            finally:
                                client.close()
                finally:
                    server.shutdown()
                    thread.join()


# run the isolation probes directly
if __name__ == "__main__":
    unittest.main()
