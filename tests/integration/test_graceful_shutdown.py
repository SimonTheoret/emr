import signal
import socket
import tempfile
import time
import unittest
from collections.abc import Iterator
from contextlib import ExitStack, closing, contextmanager
from http.client import HTTPConnection, HTTPResponse
from http.server import BaseHTTPRequestHandler
from io import BufferedIOBase
from pathlib import Path
from threading import Event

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
IN_FLIGHT = ("in-flight-a", "in-flight-b")


def tick(index: int) -> bytes:
    return f"tick{index} ".encode()


def send_chunk(output: BufferedIOBase, data: bytes) -> None:
    output.write(b"%x\r\n%s\r\n" % (len(data), data))
    output.flush()


class SlowTicks(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_POST(self) -> None:
        self.rfile.read(int(self.headers["Content-Length"]))
        self.send_response(200)
        self.send_header("Transfer-Encoding", "chunked")
        self.end_headers()
        try:
            for index in range(TICKS):
                send_chunk(self.wfile, tick(index))
                time.sleep(TICK_SECONDS)
            self.wfile.write(b"0\r\n\r\n")
        except BrokenPipeError, ConnectionResetError:
            pass

    def log_message(self, format: str, *args: object) -> None:
        pass


def gated_ticks(release: Event) -> type[BaseHTTPRequestHandler]:
    """Streams tick 0, then tick 1 once `release` is set."""

    class GatedTicks(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def do_POST(self) -> None:
            self.rfile.read(int(self.headers["Content-Length"]))
            self.send_response(200)
            self.send_header("Transfer-Encoding", "chunked")
            self.end_headers()
            try:
                send_chunk(self.wfile, tick(0))
                release.wait()
                send_chunk(self.wfile, tick(1))
                self.wfile.write(b"0\r\n\r\n")
            except BrokenPipeError, ConnectionResetError:
                pass

        def log_message(self, format: str, *args: object) -> None:
            pass

    return GatedTicks


@contextmanager
def stream_through(port: Port, identifier: str) -> Iterator[HTTPResponse]:
    """POSTs through ERM; yields the response after tick 0, then disconnects."""
    with closing(HTTPConnection(LOOPBACK, port, timeout=TIMEOUT)) as client:
        client.request(
            "POST", "/ticks", body=REQUEST_BODY, headers={"x-erm-id": identifier}
        )
        response = client.getresponse()
        received = response.read(len(tick(0)))
        if received != tick(0):
            raise AssertionError(
                f"ERM answered {response.status} with {received!r}, not {tick(0)!r}"
            )
        yield response


def is_listener_closed(port: Port) -> bool:
    try:
        with socket.create_connection((LOOPBACK, port), timeout=TIMEOUT):
            return False
    except ConnectionResetError:
        return False
    except ConnectionRefusedError:
        return True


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

    def test_finishes_and_saves_streams_in_flight_at_shutdown(self) -> None:
        for signum in (signal.SIGINT, signal.SIGTERM):
            with self.subTest(signal=signum.name):
                self.check_streams_in_flight_at_shutdown(signum)

    def check_streams_in_flight_at_shutdown(self, signum: signal.Signals) -> None:
        release = Event()
        with tempfile.TemporaryDirectory() as temporary, ExitStack() as stack:
            mocks = Path(temporary, "mocks")
            destination = stack.enter_context(upstream(gated_ticks(release)))
            stack.callback(release.set)
            recorder = stack.enter_context(
                erm("record", mocks, "--destination", destination)
            )
            streams = [
                stack.enter_context(stream_through(recorder.port, identifier))
                for identifier in IN_FLIGHT
            ]
            recorder.process.send_signal(signum)
            wait_for(
                lambda: is_listener_closed(recorder.port),
                "ERM kept accepting connections during shutdown",
            )
            self.assertIsNone(recorder.process.poll(), recorder.logs())
            release.set()
            for stream in streams:
                self.assertEqual(stream.read(), tick(1))
            self.assertEqual(
                recorder.process.wait(timeout=EXIT_TIMEOUT), 0, recorder.logs()
            )
            self.assertNotIn("ended abruptly", recorder.logs())
            self.assertEqual(
                {path.name for path in mocks.iterdir()},
                {f"{identifier}.ron" for identifier in IN_FLIGHT},
                recorder.logs(),
            )
            for identifier in IN_FLIGHT:
                recorded = (mocks / f"{identifier}.ron").read_text()
                ticks = [recorded.find(tick(index).decode()) for index in range(2)]
                self.assertTrue(0 <= ticks[0] < ticks[1], f"{identifier}: {ticks}")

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
