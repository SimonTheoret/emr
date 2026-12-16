import os
import signal
import socket
import tempfile
import unittest
from contextlib import ExitStack
from http.client import HTTPConnection
from http.server import BaseHTTPRequestHandler
from pathlib import Path
from threading import Event

from erm_test_support import FORMATS, TIMEOUT, erm, request, upstream, wait_for


COMPLETE_BODY = b"already finished\n"
FIRST_CHUNK = b"started\n"
LAST_CHUNK = b"finished\n"
ACTIVE_IDS = ("active-a", "active-b", "active-c", "active-d")


def listener_closed(port):
    try:
        with socket.create_connection(("127.0.0.1", port), timeout=TIMEOUT):
            return False
    except ConnectionResetError:
        return False
    except ConnectionRefusedError:
        return True


@unittest.skipUnless(os.name == "posix", "requires POSIX signals")
class RecorderShutdownTests(unittest.TestCase):
    def test_shutdown_drains_active_recordings_and_cleans_staging(self):
        for file_format in FORMATS:
            for signum in (signal.SIGINT, signal.SIGTERM):
                with self.subTest(file_format=file_format, signum=signum.name):
                    self.assert_clean_shutdown(file_format, signum)

    def assert_clean_shutdown(self, file_format, signum):
        release = Event()

        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, format, *args):
                pass

            def do_GET(self):
                self.send_response(200)
                if self.path == "/complete":
                    self.send_header("Content-Length", str(len(COMPLETE_BODY)))
                    self.end_headers()
                    self.wfile.write(COMPLETE_BODY)
                    return

                self.send_header("Transfer-Encoding", "chunked")
                self.end_headers()
                self.write_chunk(FIRST_CHUNK)
                if release.wait(TIMEOUT * 2):
                    self.write_chunk(LAST_CHUNK)
                    self.write_chunk(b"")
                else:
                    self.close_connection = True

            def write_chunk(self, chunk):
                self.wfile.write(f"{len(chunk):x}\r\n".encode() + chunk + b"\r\n")
                self.wfile.flush()

        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            mocks = root / "mocks"
            temp = root / "tmp"
            temp.mkdir()
            args = ("--format", file_format)
            expected = {ident: FIRST_CHUNK + LAST_CHUNK for ident in ACTIVE_IDS}
            expected["complete"] = COMPLETE_BODY
            with upstream(Handler) as destination, erm(
                "record", mocks, "--destination", destination, *args,
                env={"TMPDIR": str(temp)},
            ) as recorder:
                status, _, body = request(
                    recorder.port, "GET", "/complete", ident="complete"
                )
                self.assertEqual((status, body), (200, COMPLETE_BODY))

                with ExitStack() as connections:
                    try:
                        responses = []
                        for ident in ACTIVE_IDS:
                            connection = HTTPConnection(
                                "127.0.0.1", recorder.port, timeout=TIMEOUT
                            )
                            connections.callback(connection.close)
                            connection.request("GET", "/active", headers={"x-erm-id": ident})
                            response = connection.getresponse()
                            self.assertEqual(response.status, 200)
                            self.assertEqual(response.read(len(FIRST_CHUNK)), FIRST_CHUNK)
                            responses.append(response)

                        recorder.process.send_signal(signum)
                        wait_for(
                            lambda: listener_closed(recorder.port),
                            "ERM did not close its listener during shutdown",
                        )
                        self.assertIsNone(recorder.process.poll(), recorder.logs())
                        release.set()
                        for response in responses:
                            self.assertEqual(response.read(), LAST_CHUNK)
                    finally:
                        release.set()

                self.assertEqual(
                    recorder.process.wait(timeout=TIMEOUT), 0, recorder.logs()
                )
                self.assertEqual(
                    {path.name for path in mocks.iterdir()},
                    {f"{ident}.{file_format}" for ident in expected},
                    recorder.logs(),
                )
                self.assertEqual(list(temp.iterdir()), [], recorder.logs())

            with erm("replay", mocks, *args) as replayer:
                for ident, body in expected.items():
                    status, _, replayed = request(replayer.port, "GET", "/", ident=ident)
                    self.assertEqual((status, replayed), (200, body), ident)
