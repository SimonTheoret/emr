"""Exercise response streaming and recorded delays on an HTTP connection."""

import unittest
from contextlib import closing
from http.client import HTTPConnection, HTTPResponse
from http.server import BaseHTTPRequestHandler
from pathlib import Path
from tempfile import TemporaryDirectory
from threading import Event
from time import monotonic, sleep

from erm_test_support import FORMATS, LOOPBACK, TIMEOUT, erm, upstream, wait_for


CHUNKS = (b"first \x00", b"second \xff")
HOLD_SECONDS = 0.45
REPLAY_DELAY_FRACTION = 0.5
IDENTIFIER = "timed-response"


class ResponseStreaming(unittest.TestCase):
    def test_replays_header_and_body_gaps(self) -> None:
        for format in FORMATS:
            with self.subTest(format=format), TemporaryDirectory() as temporary:
                mocks = Path(temporary, "mocks")
                fixture = mocks / f"{IDENTIFIER}.{format}"
                extra_args = ("--format", format)
                gates = tuple(Event() for _ in CHUNKS)

                class GatedUpstream(BaseHTTPRequestHandler):
                    protocol_version = "HTTP/1.1"

                    def do_GET(self) -> None:
                        self.send_response(200)
                        self.send_header("Content-Length", str(sum(map(len, CHUNKS))))
                        self.end_headers()
                        self.wfile.flush()
                        for gate, chunk in zip(gates, CHUNKS, strict=True):
                            if not gate.wait(timeout=TIMEOUT):
                                self.close_connection = True
                                return
                            self.wfile.write(chunk)
                            self.wfile.flush()

                    def log_message(self, format: str, *args: object) -> None:
                        pass

                with upstream(GatedUpstream) as destination:
                    with erm("record", mocks, "--destination", destination, *extra_args) as recorder:
                        with closing(HTTPConnection(LOOPBACK, recorder.port, timeout=TIMEOUT)) as client:
                            response = self.get_response(client)
                            held_delays = []
                            for gate, chunk in zip(gates, CHUNKS, strict=True):
                                started = monotonic()
                                sleep(HOLD_SECONDS)
                                held_delays.append(monotonic() - started)
                                gate.set()
                                self.assertEqual(response.read(len(chunk)), chunk)
                            self.assertEqual(response.read(), b"")
                        wait_for(fixture.is_file, f"{fixture} was not published")

                with erm("replay", mocks, *extra_args) as replayer:
                    with closing(HTTPConnection(LOOPBACK, replayer.port, timeout=TIMEOUT)) as client:
                        response = self.get_response(client)
                        arrival = monotonic()
                        for chunk, held in zip(CHUNKS, held_delays, strict=True):
                            self.assertEqual(response.read(len(chunk)), chunk)
                            previous, arrival = arrival, monotonic()
                            observed = arrival - previous
                            self.assertGreaterEqual(
                                observed,
                                held * REPLAY_DELAY_FRACTION,
                                f"replay waited {observed:.3f}s before {chunk!r}, upstream held it {held:.3f}s",
                            )
                        self.assertEqual(response.read(), b"")

    def get_response(self, client: HTTPConnection) -> HTTPResponse:
        client.request("GET", "/stream", headers={"x-erm-id": IDENTIFIER})
        response = client.getresponse()
        self.assertEqual(response.status, 200)
        return response
