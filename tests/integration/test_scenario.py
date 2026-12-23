import itertools
import re
import signal
import traceback
import unittest
from collections.abc import Callable, Iterator, Mapping
from contextlib import ExitStack, contextmanager
from pathlib import Path
from tempfile import TemporaryDirectory

from erm_test_support import ErmProcess, ProcessSteps, erm, request, run_scenario

STAGES = ("setup", "phase", "teardown", "resource")
TEARDOWN_CAUSE = "teardown cause"


class StageFailure(Exception):
    """Raised by a scenario stage that a test makes fail."""


class StageInterrupt(BaseException):
    """Like `KeyboardInterrupt`: not an `Exception`, yet every cleanup still runs."""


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

    def test_first_failure_propagates_and_later_ones_become_notes(self) -> None:
        kinds: tuple[type[BaseException] | None, ...] = (
            None,
            StageFailure,
            StageInterrupt,
        )
        for chosen in itertools.product(kinds, repeat=len(STAGES)):
            errors = {
                stage: kind(stage)
                for stage, kind in zip(STAGES, chosen)
                if kind is not None
            }
            with self.subTest(errors=errors):
                self.check_failures(errors)

    def check_failures(self, errors: Mapping[str, BaseException]) -> None:
        ran: list[str] = []
        seen_by_resource: list[BaseException | None] = []

        def stage(name: str) -> Callable[[], None]:
            def run() -> None:
                ran.append(name)
                if name not in errors:
                    return
                if name != "teardown":
                    raise errors[name]
                try:
                    raise OSError(TEARDOWN_CAUSE)
                except OSError as cause:
                    raise errors[name] from cause

            return run

        @contextmanager
        def resource() -> Iterator[None]:
            try:
                yield
            except BaseException as failure:
                seen_by_resource.append(failure)
                raise
            else:
                seen_by_resource.append(None)
            finally:
                stage("resource")()

        def setup(resources: ExitStack) -> None:
            resources.enter_context(resource())
            stage("setup")()

        expected_ran = [
            name for name in STAGES if name != "phase" or "setup" not in errors
        ]
        raised = [name for name in expected_ran if name in errors]
        try:
            run_scenario(setup=setup, record=stage("phase"), teardown=stage("teardown"))
        except BaseException as error:
            self.assertIs(error, errors[raised[0]] if raised else None)
            self.assertEqual(traceback.extract_tb(error.__traceback__)[-1].name, "run")
            notes = getattr(error, "__notes__", [])
            for note, later in zip(notes, raised[1:], strict=True):
                self.assertIn("Traceback", note)
                self.assertEqual(TEARDOWN_CAUSE in note, later == "teardown")
                self.assertEqual(re.findall(r"Stage\w+: (\w+)", note), [later])
        else:
            self.assertEqual(raised, [])
        self.assertEqual(ran, expected_ran)
        before_resource = [name for name in raised if name != "resource"]
        self.assertEqual(
            seen_by_resource,
            [errors[before_resource[0]] if before_resource else None],
        )

    def test_reports_each_resource_failure_once(self) -> None:
        def fail(name: str) -> None:
            raise StageFailure(name)

        def setup(resources: ExitStack) -> None:
            resources.callback(fail, "outer")
            resources.callback(fail, "inner")

        def phase() -> None:
            raise StageFailure("phase")

        with self.assertRaises(StageFailure) as raised:
            run_scenario(setup=setup, record=phase)
        report = "".join(traceback.format_exception(raised.exception))
        self.assertEqual(
            re.findall(r"StageFailure: (\w+)", report), ["phase", "inner", "outer"]
        )
