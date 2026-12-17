import itertools
import unittest
from collections.abc import Callable, Iterator
from contextlib import contextmanager

from scenario import (
    PHASES,
    TEARDOWN,
    InvalidStepError,
    Run,
    Scenario,
    Step,
    run_scenario,
)

DOCUMENTED_PHASES = (
    "setup",
    "launch_erm_record",
    "post_launch_erm_record",
    "launch_record_requests",
    "post_launch_record_requests",
    "stop_recording_erm",
    "post_stop_recording_erm",
    "launch_erm_replay",
    "post_launch_erm_replay",
    "launch_replay_requests",
    "post_launch_replay_requests",
    "stop_replaying_erm",
    "post_stop_replaying_erm",
    "teardown",
)


class StepFailure(Exception):
    pass


def log_as(log: list[str], entry: str) -> Step:
    def step(_run: Run) -> None:
        log.append(entry)

    return step


def fail(_run: Run) -> None:
    raise StepFailure


def make_step(*_args: object) -> Step:
    return lambda _run: None


def logging_scenario(
    log: list[str], phases: tuple[str, ...], tag: str = ""
) -> Scenario:
    return Scenario(**{phase: log_as(log, tag + phase) for phase in phases})


class ScenarioTest(unittest.TestCase):
    def test_phases_are_the_documented_ones_in_order(self) -> None:
        self.assertEqual(PHASES, DOCUMENTED_PHASES)

    def test_runs_exactly_the_given_phases_in_order(self) -> None:
        for kept in itertools.product((False, True), repeat=len(PHASES)):
            given = tuple(itertools.compress(PHASES, kept))
            with self.subTest(phases=given):
                log: list[str] = []
                run_scenario(logging_scenario(log, given))
                self.assertEqual(log, list(given))

    def test_failure_skips_later_phases_but_not_teardown(self) -> None:
        for failing in PHASES:
            with self.subTest(failing=failing):
                log: list[str] = []
                scenario = logging_scenario(log, PHASES) + Scenario(**{failing: fail})
                with self.assertRaises(StepFailure) as raised:
                    run_scenario(scenario)
                reached = list(PHASES[: PHASES.index(failing) + 1])
                if failing != TEARDOWN:
                    reached.append(TEARDOWN)
                self.assertEqual(log, reached)
                self.assertIn(
                    f"in scenario phase {failing}", raised.exception.__notes__
                )

    def test_sum_runs_left_steps_before_right_ones_in_every_phase(self) -> None:
        groupings: dict[str, Callable[[Scenario, Scenario, Scenario], Scenario]] = {
            "left nested": lambda a, b, c: (a + b) + c,
            "right nested": lambda a, b, c: a + (b + c),
            "with empty": lambda a, b, c: Scenario() + a + Scenario() + b + c,
        }
        for name, combine in groupings.items():
            with self.subTest(grouping=name):
                log: list[str] = []
                a, b, c = (logging_scenario(log, PHASES, tag) for tag in "abc")
                run_scenario(combine(a, b, c))
                self.assertEqual(
                    log, [tag + phase for phase in PHASES for tag in "abc"]
                )

    def test_releases_resources_and_workdir_after_teardown(self) -> None:
        for failing in (None, *PHASES):
            with self.subTest(failing=failing):
                log: list[str] = []
                runs: list[Run] = []

                @contextmanager
                def resource() -> Iterator[None]:
                    try:
                        yield
                    finally:
                        log.append("released")

                def acquire(run: Run) -> None:
                    self.assertTrue(run.workdir.is_dir())
                    self.assertEqual(run.mock_dir.parent, run.workdir)
                    runs.append(run)
                    run.resources.enter_context(resource())

                scenario = Scenario(setup=acquire, teardown=log_as(log, TEARDOWN))
                if failing is None:
                    run_scenario(scenario)
                else:
                    with self.assertRaises(StepFailure):
                        run_scenario(scenario + Scenario(**{failing: fail}))
                self.assertEqual(log, [TEARDOWN, "released"])
                self.assertFalse(runs[0].workdir.exists())

    def test_teardown_failure_is_noted_on_the_phase_failure(self) -> None:
        with self.assertRaises(StepFailure) as raised:
            run_scenario(Scenario(launch_erm_replay=fail, teardown=self.fail_teardown))
        notes = "\n".join(raised.exception.__notes__)
        self.assertIn("in scenario phase launch_erm_replay", notes)
        self.assertIn("teardown failed too", notes)
        self.assertIn("RuntimeError: teardown broke", notes)

    def fail_teardown(self, _run: Run) -> None:
        raise RuntimeError("teardown broke")

    def test_rejects_a_step_that_returns_a_value(self) -> None:
        factory = Scenario(setup=make_step)  # ty: ignore[invalid-argument-type]
        valid = Scenario(setup=make_step())
        scenarios = {
            "alone": factory,
            "first": factory + valid,
            "second": valid + factory,
        }
        for name, scenario in scenarios.items():
            with self.subTest(scenario=name):
                with self.assertRaises(InvalidStepError):
                    run_scenario(scenario)

    def test_sum_rejects_other_types(self) -> None:
        with self.assertRaises(TypeError):
            Scenario() + 1

    def test_closing_resources_keeps_the_workdir(self) -> None:
        def close_resources(run: Run) -> None:
            run.resources.close()

        def check_workdir(run: Run) -> None:
            self.assertTrue(run.workdir.is_dir())

        run_scenario(Scenario(setup=close_resources, teardown=check_workdir))


if __name__ == "__main__":
    unittest.main()
