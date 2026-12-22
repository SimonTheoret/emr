import signal
import socket
import tempfile
import time
import unittest
from collections.abc import Iterator
from contextlib import closing, contextmanager
from http.server import BaseHTTPRequestHandler
from pathlib import Path

from erm_test_support import (
    LOOPBACK,
    TIMEOUT,
    ErmProcess,
    Port,
    erm,
    upstream,
    wait_for,
)

TICKS = 50
TICK_SECONDS = 0.05
# Saving copies the request body while ERM stops serving, which widens the window
# in which an exchange can be lost at shutdown.
REQUEST_BODY = b"a" * (8 * 1024 * 1024)
# A debug build under load takes seconds to write the large exchange.
EXIT_TIMEOUT = 60


def tick(index: int) -> bytes:
    return f"tick{index} ".encode()


class SlowTicks(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_POST(self) -> None:
        self.rfile.read(int(self.headers["Content-Length"]))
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


@contextmanager
def stream_through(port: Port, identifier: str) -> Iterator[socket.socket]:
    """Sends a POST through ERM, yields once the first tick arrives, then disconnects."""
    with closing(socket.create_connection((LOOPBACK, port), timeout=TIMEOUT)) as client:
        client.sendall(
            f"POST /ticks HTTP/1.1\r\nHost: {LOOPBACK}\r\nx-erm-id: {identifier}\r\n"
            f"Content-Length: {len(REQUEST_BODY)}\r\n\r\n".encode()
            + REQUEST_BODY
        )
        received = b""
        while tick(0) not in received:
            data = client.recv(4096)
            if not data:
                raise AssertionError(
                    f"ERM closed the stream before {tick(0)!r}: {received!r}"
                )
            received += data
        yield client


def start_shutdown(recorder: ErmProcess, signum: signal.Signals) -> None:
    recorder.process.send_signal(signum)
    wait_for(
        lambda: "Shutting down" in recorder.logs(), "ERM never started shutting down"
    )


class GracefulShutdownTest(unittest.TestCase):
    def test_saves_a_stream_the_client_leaves_during_shutdown(self) -> None:
        for signum in (signal.SIGINT, signal.SIGTERM):
            with self.subTest(signal=signum.name):
                self.check_stream_left_during_shutdown(signum)

    def check_stream_left_during_shutdown(self, signum: signal.Signals) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            mocks = Path(temporary, "mocks")
            fixture = mocks / "left.ron"
            with upstream(SlowTicks) as destination:
                with erm("record", mocks, "--destination", destination) as recorder:
                    with stream_through(recorder.port, "left"):
                        start_shutdown(recorder, signum)
                    self.assertEqual(
                        recorder.process.wait(timeout=EXIT_TIMEOUT), 0, recorder.logs()
                    )
                    self.assertIn("ended abruptly (Partial)", recorder.logs())

            self.assertTrue(
                fixture.is_file(), "ERM exited without writing the exchange"
            )
            recorded = fixture.read_text()
            self.assertIn(tick(0).decode(), recorded)
            self.assertNotIn(tick(TICKS - 1).decode(), recorded)
            self.assertFalse((mocks / ".erm-staging").exists())

    def test_fails_when_a_write_fails_during_shutdown(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            mocks = Path(temporary, "mocks")
            with upstream(SlowTicks) as destination:
                with erm(
                    "record", mocks, "--destination", destination, check_exit=False
                ) as recorder:
                    with stream_through(recorder.port, "lost"):
                        start_shutdown(recorder, signal.SIGINT)
                        mocks.rename(Path(temporary, "moved"))
                        mocks.write_text("")
                    self.assertNotEqual(
                        recorder.process.wait(timeout=EXIT_TIMEOUT), 0, recorder.logs()
                    )
                    self.assertIn("Error with exchange", recorder.logs())
