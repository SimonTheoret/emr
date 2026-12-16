"""Recording publication across HTTP failures and file replacement."""

import os
import tempfile
import unittest
from contextlib import closing
from http.client import HTTPConnection, IncompleteRead
from http.server import BaseHTTPRequestHandler
from pathlib import Path
from threading import Event

from erm_test_support import FORMATS, LOOPBACK, TIMEOUT, erm, request, upstream, wait_for


IDENTIFIER = "replaceable"
ORIGINAL = b"original body\n"
PARTIAL = b"interrupted body\n"
REPLACEMENT = b"replacement body\n"


@unittest.skipUnless(os.name == "posix", "requires replacing a file with an open reader")
class RecordingPublicationTests(unittest.TestCase):
    def test_failed_exchange_preserves_fixture_until_complete_replacement(self) -> None:
        for recording_format in FORMATS:
            with self.subTest(format=recording_format):
                self.check_publication(recording_format)

    def check_publication(self, recording_format: str) -> None:
        interrupt = Event()

        class Upstream(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def do_GET(self) -> None:
                body = {
                    "/original": ORIGINAL,
                    "/interrupted": PARTIAL,
                    "/replacement": REPLACEMENT,
                }[self.path]
                truncated = self.path == "/interrupted"
                content_length = len(body) + int(truncated)
                self.send_response(200)
                self.send_header("Content-Length", str(content_length))
                self.end_headers()
                self.wfile.write(body)
                self.wfile.flush()
                if truncated:
                    interrupt.wait(TIMEOUT * 2)
                    self.close_connection = True

            def log_message(self, format: str, *args: object) -> None:
                pass

        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            mocks = root / "mocks"
            fixture = mocks / f"{IDENTIFIER}.{recording_format}"
            format_args = ("--format", recording_format)
            with upstream(Upstream) as destination:
                args = ("--destination", destination, *format_args)
                with erm("record", mocks, *args, env={"TMPDIR": directory}) as recorder:
                    self.assert_exchange(recorder.port, "/original", ORIGINAL)
                    wait_for(fixture.is_file, f"{fixture.name} was never published")
                    original_fixture = fixture.read_bytes()
                    connection = HTTPConnection(LOOPBACK, recorder.port, timeout=TIMEOUT)
                    with closing(connection) as client:
                        try:
                            client.request(
                                "GET", "/interrupted", headers={"x-erm-id": IDENTIFIER}
                            )
                            response = client.getresponse()
                            self.assertEqual(response.status, 200)
                            self.assertEqual(response.read(len(PARTIAL)), PARTIAL)
                        finally:
                            interrupt.set()
                        with self.assertRaises(IncompleteRead):
                            response.read()

                self.assertEqual(fixture.read_bytes(), original_fixture)
                self.assertEqual(set(mocks.iterdir()), {fixture})
                with fixture.open("rb") as original_reader:
                    with erm("record", mocks, *args, env={"TMPDIR": directory}) as recorder:
                        self.assert_exchange(recorder.port, "/replacement", REPLACEMENT)

                        def published_replacement() -> bytes:
                            current = fixture.read_bytes()
                            return current if current != original_fixture else b""

                        published = wait_for(
                            published_replacement, f"{fixture.name} was never replaced"
                        )
                        self.assertEqual(original_reader.read(), original_fixture)

                self.assertEqual(fixture.read_bytes(), published)
                self.assertEqual(set(mocks.iterdir()), {fixture})

            with erm("replay", mocks, *format_args) as replayer:
                self.assert_exchange(replayer.port, "/replacement", REPLACEMENT)

    def assert_exchange(self, port: int, path: str, expected: bytes) -> None:
        status, _, body = request(port, "GET", path, ident=IDENTIFIER)
        self.assertEqual((status, body), (200, expected))
