import random
import string
import tempfile
import unittest
from dataclasses import dataclass
from http.server import BaseHTTPRequestHandler
from pathlib import Path

from erm_test_support import FORMATS, erm, request, upstream, wait_for


SEEDS_AND_BODY_SIZES = ((0, 1), (1, 257), (42, 4097), (4294967295, 65537))
TOKEN_CHARS = string.ascii_letters + string.digits


@dataclass
class GeneratedResponse:
    body: bytes
    headers: dict[str, list[str]]


def generate_response(seed: int, body_size: int) -> GeneratedResponse:
    rng = random.Random(seed)
    body = rng.randbytes(body_size)

    def token(length: int) -> str:
        return "".join(rng.choices(TOKEN_CHARS, k=length))

    headers = {
        "Content-Type": ["application/octet-stream"],
        "Set-Cookie": [f"session-{index}={token(16)}; Path=/" for index in range(2)],
    }
    for index in range(rng.randint(2, 5)):
        name = f"x-replay-{index}-{token(8).lower()}"
        headers[name] = [
            f"{value_index}-{token(rng.randint(1, 32))}"
            for value_index in range(index + 1)
        ]
    return GeneratedResponse(body, headers)


class RecordReplayTest(unittest.TestCase):
    def test_replays_binary_exchange_after_upstream_stops(self) -> None:
        for recording_format in FORMATS:
            for seed, body_size in SEEDS_AND_BODY_SIZES:
                with self.subTest(
                    format=recording_format, seed=seed, body_size=body_size
                ):
                    self.check_offline_replay(
                        recording_format, generate_response(seed, body_size)
                    )

    def check_offline_replay(
        self, recording_format: str, expected: GeneratedResponse
    ) -> None:
        class BinaryResponse(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def do_GET(self) -> None:
                self.send_response(201)
                for name, values in expected.headers.items():
                    for value in values:
                        self.send_header(name, value)
                self.send_header("Content-Length", str(len(expected.body)))
                self.end_headers()
                self.wfile.write(expected.body)

            def log_message(self, format: str, *args: object) -> None:
                pass

        with tempfile.TemporaryDirectory() as temporary:
            mocks = Path(temporary, "mocks")
            identifier = "binary-response"
            fixture = mocks / f"{identifier}.{recording_format}"
            format_args = ("--format", recording_format)
            with upstream(BinaryResponse) as destination:
                with erm(
                    "record", mocks, "--destination", destination, *format_args
                ) as recorder:
                    self.assert_exchange(recorder.port, identifier, expected)
                    wait_for(fixture.is_file, f"{fixture.name} was never published")
                    self.assertEqual(recorder.stop(), 0, recorder.logs())

            with erm("replay", mocks, *format_args) as replayer:
                self.assert_exchange(replayer.port, identifier, expected)
                self.assertEqual(replayer.stop(), 0, replayer.logs())

    def assert_exchange(
        self, port: int, identifier: str, expected: GeneratedResponse
    ) -> None:
        status, headers, body = request(port, "GET", "/binary", x_erm_id=identifier)
        self.assertEqual(status, 201)
        for name, values in expected.headers.items():
            self.assertEqual(headers.get_all(name), values, name)
        self.assertEqual(body, expected.body)
