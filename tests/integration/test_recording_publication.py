import os
import tempfile
import unittest
from collections.abc import Iterator
from contextlib import closing, contextmanager
from http.client import HTTPConnection, IncompleteRead
from http.server import BaseHTTPRequestHandler
from pathlib import Path
from threading import Event, Thread

from erm_test_support import (
    FORMATS,
    LOOPBACK,
    TIMEOUT,
    Port,
    erm,
    request,
    upstream,
    wait_for,
)

IDENTIFIER = "replaceable"
ORIGINAL = b"original body\n"
FIRST = b"interrupted "
SECOND = b"body\n"
PARTIAL = FIRST + SECOND
# Announced in Content-Length but never sent.
MISSING = 1
# ~1 MiB, so a concurrent reader catches a non-atomic write.
REPLACEMENT = b"replacement body\n" * 60_000
# A loaded debug build takes seconds to write REPLACEMENT.
WRITE_TIMEOUT = 30
ABRUPT_WARNING = f'exchange "{IDENTIFIER}" ended abruptly (Failed)'

type FileSize = int


class CompleteBodies(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_GET(self) -> None:
        body = {"/original": ORIGINAL, "/replacement": REPLACEMENT}[self.path]
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, format: str, *args: object) -> None:
        pass


@contextmanager
def watch_sizes(path: Path) -> Iterator[set[FileSize | None]]:
    """Yields the sizes `path` takes during the block; None while missing."""
    sizes: set[FileSize | None] = set()
    stop = Event()

    def stat_until_stopped() -> None:
        while not stop.is_set():
            try:
                sizes.add(path.stat().st_size)
            except FileNotFoundError:
                sizes.add(None)

    watcher = Thread(target=stat_until_stopped)
    watcher.start()
    try:
        yield sizes
    finally:
        stop.set()
        watcher.join()


def wait_for_replacement(
    fixture: Path, previous: bytes, timeout: float = TIMEOUT
) -> bytes:
    def replaced() -> bytes:
        current = fixture.read_bytes()
        return current if current != previous else b""

    return wait_for(replaced, f"{fixture.name} was never replaced", timeout)


class RecordingPublicationTests(unittest.TestCase):
    def test_truncated_exchange_replaces_fixture(self) -> None:
        for recording_format in FORMATS:
            with self.subTest(format=recording_format):
                self.check_truncated_replacement(recording_format)

    @unittest.skipUnless(os.name == "posix", "Windows cannot replace an open file")
    def test_complete_exchange_replaces_fixture(self) -> None:
        for recording_format in FORMATS:
            with self.subTest(format=recording_format):
                self.check_complete_replacement(recording_format)

    def check_truncated_replacement(self, recording_format: str) -> None:
        resume = Event()
        interrupt = Event()

        class TruncatingUpstream(CompleteBodies):
            def do_GET(self) -> None:
                if self.path != "/interrupted":
                    super().do_GET()
                    return
                self.send_response(200)
                self.send_header("Content-Length", str(len(PARTIAL) + MISSING))
                self.end_headers()
                self.wfile.write(FIRST)
                self.wfile.flush()
                resume.wait(TIMEOUT * 2)
                self.wfile.write(SECOND)
                self.wfile.flush()
                interrupt.wait(TIMEOUT * 2)
                self.close_connection = True

        with tempfile.TemporaryDirectory() as directory:
            mocks = Path(directory) / "mocks"
            fixture = mocks / f"{IDENTIFIER}.{recording_format}"
            format_args = ("--format", recording_format)
            with upstream(TruncatingUpstream) as destination:
                args = ("--destination", destination, *format_args)
                with erm("record", mocks, *args) as recorder:
                    original = self.record_original(recorder.port, fixture)
                    connection = HTTPConnection(
                        LOOPBACK, recorder.port, timeout=TIMEOUT
                    )
                    with closing(connection) as client:
                        try:
                            client.request(
                                "GET", "/interrupted", headers={"x-erm-id": IDENTIFIER}
                            )
                            response = client.getresponse()
                            self.assertEqual(response.status, 200)
                            self.assertEqual(response.read(len(FIRST)), FIRST)
                            resume.set()
                            self.assertEqual(response.read(len(SECOND)), SECOND)
                        finally:
                            resume.set()
                            interrupt.set()
                        with self.assertRaises(IncompleteRead):
                            response.read()
                    wait_for_replacement(fixture, original)
                    wait_for(
                        lambda: ABRUPT_WARNING in recorder.logs(),
                        "ERM never warned that the body ended abruptly",
                    )

            self.assertEqual(set(mocks.iterdir()), {fixture})
            with erm("replay", mocks, *format_args) as replayer:
                self.assert_exchange(replayer.port, "/interrupted", PARTIAL)

    def check_complete_replacement(self, recording_format: str) -> None:
        with tempfile.TemporaryDirectory() as directory:
            mocks = Path(directory) / "mocks"
            fixture = mocks / f"{IDENTIFIER}.{recording_format}"
            format_args = ("--format", recording_format)
            with upstream(CompleteBodies) as destination:
                args = ("--destination", destination, *format_args)
                with erm("record", mocks, *args) as recorder:
                    original = self.record_original(recorder.port, fixture)
                with fixture.open("rb") as original_reader:
                    with erm("record", mocks, *args) as recorder:
                        with watch_sizes(fixture) as sizes:
                            self.assert_exchange(
                                recorder.port, "/replacement", REPLACEMENT
                            )
                            published = wait_for_replacement(
                                fixture, original, WRITE_TIMEOUT
                            )
                    self.assertEqual(original_reader.read(), original)
                self.assertLessEqual(
                    sizes,
                    {len(original), len(published)},
                    "a reader saw the fixture missing or partly written",
                )

            self.assertEqual(fixture.read_bytes(), published)
            self.assertEqual(set(mocks.iterdir()), {fixture})
            with erm("replay", mocks, *format_args) as replayer:
                self.assert_exchange(replayer.port, "/replacement", REPLACEMENT)

    def record_original(self, port: Port, fixture: Path) -> bytes:
        self.assert_exchange(port, "/original", ORIGINAL)
        wait_for(fixture.is_file, f"{fixture.name} was never published")
        return fixture.read_bytes()

    def assert_exchange(self, port: Port, path: str, expected: bytes) -> None:
        status, _, body = request(port, "GET", path, x_erm_id=IDENTIFIER)
        self.assertEqual((status, body), (200, expected))
