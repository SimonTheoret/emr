import random
import string
import unittest
from dataclasses import dataclass
from http.server import BaseHTTPRequestHandler

from scenario import (
    Format,
    Mode,
    Request,
    Run,
    Scenario,
    recorder,
    replayer,
    round_trip,
    run_scenario,
    upstream_until_replay,
)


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
        for recording_format in Format:
            for seed, body_size in SEEDS_AND_BODY_SIZES:
                with self.subTest(
                    format=recording_format, seed=seed, body_size=body_size
                ):
                    self.check_offline_replay(
                        recording_format, generate_response(seed, body_size)
                    )

    def check_offline_replay(
        self, recording_format: Format, expected: GeneratedResponse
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

        binary = Request("GET", "/binary", ident="binary-response")

        def check_recording(run: Run) -> None:
            (response,) = run.give_responses(Mode.RECORD, binary)
            self.assertEqual(response.status, 201)
            for name, values in expected.headers.items():
                received = [v for n, v in response.headers if n.lower() == name.lower()]
                self.assertEqual(received, values, name)
            self.assertEqual(response.body, expected.body)

        run_scenario(
            upstream_until_replay(BinaryResponse)
            + recorder(recording_format)
            + round_trip(recording_format, binary)
            + replayer(recording_format)
            + Scenario(post_launch_record_requests=check_recording)
        )
