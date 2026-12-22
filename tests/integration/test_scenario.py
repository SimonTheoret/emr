import signal
import unittest
from contextlib import ExitStack
from pathlib import Path
from tempfile import TemporaryDirectory

from erm_test_support import ErmProcess, ProcessSteps, erm, request, run_scenario


class ScenarioTest(unittest.TestCase):
    def test_runs_optional_steps_in_order(self) -> None:
        for explicit_stop in (False, True):
            with self.subTest(explicit_stop=explicit_stop):
                self.check_step_order(explicit_stop)

    def check_step_order(self, explicit_stop: bool) -> None:
        events: list[str] = []
        mocks = Path(self.enterContext(TemporaryDirectory())) / "mocks"

        def setup(resources: ExitStack) -> None:
            events.append("setup")
            mocks.mkdir()
            resources.callback(mocks.rmdir)

        def post_launch(process: ErmProcess) -> None:
            self.assertIsNone(process.process.poll())
            events.append("post-launch")

        def send_request(process: ErmProcess) -> None:
            self.assertEqual(
                request(process.port, "GET", "/lookup", x_erm_id="absent")[0], 404
            )
            events.append("requests")

        def stop(process: ErmProcess) -> None:
            self.assertIsNone(process.process.poll())
            self.assertEqual(process.stop(signal.SIGINT), 0)
            events.append("stop")

        def post_stop(process: ErmProcess) -> None:
            self.assertEqual(process.process.poll(), 0)
            self.assertIn("Shutting down ERM now", process.logs())
            events.append("post-stop")

        def teardown() -> None:
            self.assertTrue(mocks.is_dir())
            events.append("teardown")

        run_scenario(
            setup=setup,
            record=lambda: events.append("record-without-erm"),
            replay=ProcessSteps(
                launch=lambda: erm("replay", mocks),
                post_launch=post_launch,
                requests=send_request,
                post_requests=lambda _: events.append("post-requests"),
                stop=stop if explicit_stop else None,
                post_stop=post_stop,
            ),
            teardown=teardown,
        )
        self.assertEqual(
            events,
            [
                "setup",
                "record-without-erm",
                "post-launch",
                "requests",
                "post-requests",
                *(["stop"] if explicit_stop else []),
                "post-stop",
                "teardown",
            ],
        )
        self.assertFalse(mocks.exists())

    def test_stops_erm_and_runs_teardown_after_request_failure(self) -> None:
        processes: list[ErmProcess] = []
        exit_codes: list[int | None] = []

        def failed_request(process: ErmProcess) -> None:
            processes.append(process)
            raise AssertionError("request failed")

        def teardown() -> None:
            exit_codes.append(processes[0].process.poll())

        with (
            TemporaryDirectory() as mocks,
            self.assertRaisesRegex(AssertionError, "request failed"),
        ):
            run_scenario(
                replay=ProcessSteps(
                    launch=lambda: erm("replay", Path(mocks)),
                    requests=failed_request,
                ),
                teardown=teardown,
            )
        self.assertEqual(exit_codes, [0])
