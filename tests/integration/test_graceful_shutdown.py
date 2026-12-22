import signal
import socket
import tempfile
import time
import unittest
from http.server import BaseHTTPRequestHandler
from pathlib import Path

from erm_test_support import LOOPBACK, TIMEOUT, Port, erm, upstream, wait_for

TICKS = 50
TICK_SECONDS = 0.05
# Losing the exchange depends on a race inside ERM, so each signal gets several tries.
ATTEMPTS = 3


def tick(index: int) -> bytes:
    return f"tick{index} ".encode()


class SlowTicks(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_GET(self) -> None:
        self.send_response(200)
        self.send_header("Transfer-Encoding", "chunked")
        self.end_headers()
        try:
            for index in range(TICKS):
                chunk = tick(index)
                self.wfile.write(b"%x\r\n%s\r\n" % (len(chunk), chunk))
                self.wfile.flush()
                time.sleep(TICK_SECONDS)
            self.wfile.write(b"0\r\n\r\n")
        except BrokenPipeError, ConnectionResetError:
            pass

    def log_message(self, format: str, *args: object) -> None:
        pass


def start_stream(port: Port, identifier: str) -> socket.socket:
    """Sends a GET through ERM and returns the connection once the first tick arrives."""
    client = socket.create_connection((LOOPBACK, port), timeout=TIMEOUT)
    client.sendall(
        f"GET /ticks HTTP/1.1\r\nHost: {LOOPBACK}\r\nx-erm-id: {identifier}\r\n\r\n".encode()
    )
    received = b""
    while tick(0) not in received:
        data = client.recv(4096)
        if not data:
            raise AssertionError(
                f"ERM closed the stream before {tick(0)!r}: {received!r}"
            )
        received += data
    return client


class GracefulShutdownTest(unittest.TestCase):
    def test_saves_a_stream_the_client_leaves_during_shutdown(self) -> None:
        for signum in (signal.SIGINT, signal.SIGTERM):
            for attempt in range(ATTEMPTS):
                with self.subTest(signal=signum.name, attempt=attempt):
                    self.check_stream_left_during_shutdown(signum)

    def check_stream_left_during_shutdown(self, signum: signal.Signals) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            mocks = Path(temporary, "mocks")
            fixture = mocks / "left.ron"
            with upstream(SlowTicks) as destination:
                with erm("record", mocks, "--destination", destination) as recorder:
                    client = start_stream(recorder.port, "left")
                    recorder.process.send_signal(signum)
                    wait_for(
                        lambda: "Shutting down" in recorder.logs(),
                        "ERM never started shutting down",
                    )
                    client.close()
                    self.assertEqual(
                        recorder.process.wait(timeout=TIMEOUT), 0, recorder.logs()
                    )
                    self.assertIn("ended abruptly (Partial)", recorder.logs())

            self.assertTrue(
                fixture.is_file(), "ERM exited without writing the exchange"
            )
            recorded = fixture.read_text()
            self.assertIn(tick(0).decode(), recorded)
            self.assertNotIn(tick(TICKS - 1).decode(), recorded)
