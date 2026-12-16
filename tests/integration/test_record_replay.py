import tempfile
import unittest
from http.server import BaseHTTPRequestHandler
from pathlib import Path

from erm_test_support import FORMATS, erm, request, upstream, wait_for


BODY = b"first\x00\x80\xff\r\nlast"
COOKIES = ["one=1; Path=/", "two=2; Path=/"]


class BinaryResponse(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_GET(self) -> None:
        self.send_response(201)
        self.send_header("Content-Type", "application/octet-stream")
        for cookie in COOKIES:
            self.send_header("Set-Cookie", cookie)
        self.send_header("Content-Length", str(len(BODY)))
        self.end_headers()
        self.wfile.write(BODY)

    def log_message(self, format: str, *args: object) -> None:
        pass


class RecordReplayTest(unittest.TestCase):
    def test_replays_binary_exchange_after_upstream_stops(self) -> None:
        for recording_format in FORMATS:
            with (
                self.subTest(format=recording_format),
                tempfile.TemporaryDirectory() as temporary,
            ):
                mocks = Path(temporary, "mocks")
                identifier = "binary-response"
                fixture = mocks / f"{identifier}.{recording_format}"
                format_args = ("--format", recording_format)
                with upstream(BinaryResponse) as destination:
                    with erm(
                        "record", mocks, "--destination", destination, *format_args
                    ) as recorder:
                        self.assert_exchange(recorder.port, identifier)
                        wait_for(fixture.is_file, f"{fixture.name} was never published")
                        self.assertEqual(recorder.stop(), 0, recorder.logs())

                with erm("replay", mocks, *format_args) as replayer:
                    self.assert_exchange(replayer.port, identifier)
                    self.assertEqual(replayer.stop(), 0, replayer.logs())

    def assert_exchange(self, port: int, identifier: str) -> None:
        status, headers, body = request(port, "GET", "/binary", ident=identifier)
        self.assertEqual(status, 201)
        self.assertEqual(headers.get("Content-Type"), "application/octet-stream")
        self.assertEqual(headers.get_all("Set-Cookie"), COOKIES)
        self.assertEqual(body, BODY)
