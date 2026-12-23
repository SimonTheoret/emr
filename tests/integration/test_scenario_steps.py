import signal
import unittest
from http.server import BaseHTTPRequestHandler
from urllib.parse import urlsplit

from erm_test_support import ErmProcess, request
from scenario import (
    DuplicateResourceError,
    ErmExitError,
    Format,
    MissingResourceError,
    Mode,
    Request,
    Run,
    Scenario,
    Step,
    launch_erm,
    make_mock_dir,
    run_scenario,
    send,
    serve_upstream,
    stop_erm,
    stop_upstream,
    wait_for_mocks,
)

ECHOED = "x-echo"
# Out of sorted order: ERM may reorder header names, but not a name's values.
COOKIES = ("b=2", "a=1")

REQUESTS = (
    Request("GET", "/first", ident="first", headers={ECHOED: "sent"}),
    Request("POST", "/second", ident="second", body=b"\x00payload\xff"),
)


def describe(method: str, path: str, body: bytes) -> bytes:
    return method.encode() + b" " + path.encode() + b" " + body


class Describing(BaseHTTPRequestHandler):
    """Answers with repeated headers, the request's ECHOED and a body describing it."""

    protocol_version = "HTTP/1.1"

    def do_GET(self) -> None:
        body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        answer = describe(self.command, self.path, body)
        self.send_response(200)
        if (echo := self.headers.get(ECHOED)) is not None:
            self.send_header(ECHOED, echo)
        for cookie in COOKIES:
            self.send_header("Set-Cookie", cookie)
        self.send_header("Content-Length", str(len(answer)))
        self.end_headers()
        self.wfile.write(answer)

    do_POST = do_GET

    def log_message(self, format: str, *args: object) -> None:
        pass


def is_upstream_up(run: Run) -> bool:
    port = urlsplit(run.give_upstream().url).port
    assert port is not None
    try:
        request(port, "GET", "/")
    except ConnectionRefusedError:
        return False
    return True


def record(recording_format: Format, *requests: Request) -> Scenario:
    return Scenario(
        setup=serve_upstream(Describing),
        launch_erm_record=launch_erm(Mode.RECORD, "--format", recording_format),
        launch_record_requests=send(Mode.RECORD, *requests),
        stop_recording_erm=stop_erm(Mode.RECORD),
    )


def fail(_run: Run) -> None:
    raise RuntimeError("later phase failed")


class ScenarioStepsTest(unittest.TestCase):
    def test_steps_record_then_replay_offline(self) -> None:
        for recording_format in Format:
            with self.subTest(format=recording_format):

                def check_recording(run: Run) -> None:
                    recorded = run.give_responses(Mode.RECORD, *REQUESTS)
                    expected = [
                        describe(r.method, r.path, r.body or b"") for r in REQUESTS
                    ]
                    self.assertEqual([r.body for r in recorded], expected)
                    self.assertIn((ECHOED, "sent"), recorded[0].headers)
                    for response in recorded:
                        cookies = [v for n, v in response.headers if n == "set-cookie"]
                        self.assertEqual(cookies, list(COOKIES))
                    self.assertTrue(is_upstream_up(run))

                def check_mocks(run: Run) -> None:
                    names = sorted(
                        mock.name
                        for mock in run.mock_dir.iterdir()
                        if not mock.name.startswith(".")
                    )
                    expected = [f"{r.ident}.{recording_format}" for r in REQUESTS]
                    self.assertEqual(names, expected)

                def check_offline(run: Run) -> None:
                    self.assertFalse(is_upstream_up(run))

                def check_replay(run: Run) -> None:
                    replayed = run.give_responses(Mode.REPLAY, *REQUESTS)
                    self.assertEqual(len(replayed), len(REQUESTS))
                    self.assertEqual(
                        replayed, run.give_responses(Mode.RECORD, *REQUESTS)
                    )

                idents = [r.ident for r in REQUESTS if r.ident is not None]
                run_scenario(
                    record(recording_format, *REQUESTS)
                    + Scenario(
                        post_launch_record_requests=wait_for_mocks(
                            recording_format, *idents
                        ),
                        post_stop_recording_erm=stop_upstream,
                        launch_erm_replay=launch_erm(
                            Mode.REPLAY, "--format", recording_format
                        ),
                        post_launch_erm_replay=check_offline,
                        launch_replay_requests=send(Mode.REPLAY, *REQUESTS),
                        post_launch_replay_requests=check_replay,
                        stop_replaying_erm=stop_erm(Mode.REPLAY),
                    )
                    + Scenario(
                        post_launch_record_requests=check_recording,
                        post_stop_recording_erm=check_mocks,
                    )
                )

    def test_wait_for_mocks_requires_the_given_format(self) -> None:
        with self.assertRaises(AssertionError) as raised:
            run_scenario(
                record(Format.RON, REQUESTS[0])
                + Scenario(
                    post_launch_record_requests=wait_for_mocks(Format.JSON, "first")
                )
            )
        self.assertIn("first.json was never recorded", str(raised.exception))

    def test_stop_erm_reports_a_non_zero_exit(self) -> None:
        with self.assertRaises(ErmExitError) as raised:
            run_scenario(
                Scenario(
                    setup=make_mock_dir,
                    launch_erm_replay=launch_erm(Mode.REPLAY),
                    stop_replaying_erm=stop_erm(Mode.REPLAY, signal.SIGKILL),
                )
            )
        self.assertIn(
            "in scenario phase stop_replaying_erm", raised.exception.__notes__
        )

    def test_stops_erm_when_a_later_phase_fails(self) -> None:
        launched: list[ErmProcess] = []

        def keep_replayer(run: Run) -> None:
            launched.append(run.give_erm(Mode.REPLAY))

        with self.assertRaises(RuntimeError):
            run_scenario(
                Scenario(
                    setup=make_mock_dir,
                    launch_erm_replay=launch_erm(Mode.REPLAY),
                    post_launch_erm_replay=keep_replayer,
                    launch_replay_requests=fail,
                )
            )
        self.assertIsNotNone(launched[0].process.poll())

    def test_launch_erm_refuses_a_second_running_erm_in_a_mode(self) -> None:
        with self.assertRaises(DuplicateResourceError):
            run_scenario(
                Scenario(
                    setup=make_mock_dir,
                    launch_erm_replay=launch_erm(Mode.REPLAY),
                    post_launch_erm_replay=launch_erm(Mode.REPLAY),
                )
            )

    def test_steps_fail_fast_without_their_resource(self) -> None:
        steps: dict[str, Step] = {
            "send": send(Mode.RECORD, Request("GET", "/")),
            "launch recorder": launch_erm(Mode.RECORD),
            "stop erm": stop_erm(Mode.REPLAY),
            "stop upstream": stop_upstream,
        }
        for name, step in steps.items():
            with self.subTest(step=name):
                with self.assertRaises(MissingResourceError):
                    run_scenario(Scenario(setup=step))


if __name__ == "__main__":
    unittest.main()
