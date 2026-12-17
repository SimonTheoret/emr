"""Run integration tests as scenarios: a fixed sequence of optional phases."""

import tempfile
import traceback
from collections.abc import Callable
from contextlib import ExitStack
from dataclasses import dataclass, fields
from pathlib import Path

TEARDOWN = "teardown"


class InvalidStepError(TypeError):
    """A step returned a value: it is probably a step factory that was never called."""


@dataclass
class Run:
    """State shared by the steps of one scenario run.

    `resources` is closed after teardown; steps register what they start on it."""

    workdir: Path
    resources: ExitStack

    @property
    def mock_dir(self) -> Path:
        return self.workdir / "mocks"


# An action run during one phase of a scenario.
type Step = Callable[[Run], None]


@dataclass(frozen=True)
class Scenario:
    """One optional step per phase; phases run in field order and teardown always runs.

    `a + b` runs `a`'s step, then `b`'s, in every phase."""

    setup: Step | None = None
    launch_erm_record: Step | None = None
    post_launch_erm_record: Step | None = None
    launch_record_requests: Step | None = None
    post_launch_record_requests: Step | None = None
    stop_recording_erm: Step | None = None
    post_stop_recording_erm: Step | None = None
    launch_erm_replay: Step | None = None
    post_launch_erm_replay: Step | None = None
    launch_replay_requests: Step | None = None
    post_launch_replay_requests: Step | None = None
    stop_replaying_erm: Step | None = None
    post_stop_replaying_erm: Step | None = None
    teardown: Step | None = None

    def __add__(self, other: object) -> Scenario:
        if not isinstance(other, Scenario):
            return NotImplemented
        return Scenario(
            **{
                phase: _chain(getattr(self, phase), getattr(other, phase))
                for phase in PHASES
            }
        )


PHASES = tuple(phase.name for phase in fields(Scenario))


def run_scenario(scenario: Scenario) -> None:
    """Run every phase in a private workdir, then release the run's resources.

    A teardown failure after a phase failure is added as a note to the phase's error."""
    with ExitStack() as owned:
        workdir = owned.enter_context(tempfile.TemporaryDirectory(prefix="erm-"))
        run = Run(Path(workdir), owned.enter_context(ExitStack()))
        try:
            for phase in PHASES:
                if phase != TEARDOWN:
                    _run_phase(scenario, phase, run)
        except BaseException as error:
            _run_teardown_after(error, scenario, run)
            raise
        _run_phase(scenario, TEARDOWN, run)


def _run_teardown_after(error: BaseException, scenario: Scenario, run: Run) -> None:
    try:
        _run_phase(scenario, TEARDOWN, run)
    except Exception as teardown_error:
        trace = traceback.format_exception(teardown_error, chain=False)
        error.add_note("teardown failed too:\n" + "".join(trace))


def _run_phase(scenario: Scenario, phase: str, run: Run) -> None:
    step = getattr(scenario, phase)
    if step is None:
        return
    try:
        _call_step(step, run)
    except BaseException as error:
        error.add_note(f"in scenario phase {phase}")
        raise


def _call_step(step: Callable[[Run], object], run: Run) -> None:
    returned = step(run)
    if returned is not None:
        raise InvalidStepError(f"step {step!r} returned {returned!r}")


def _chain(first: Step | None, second: Step | None) -> Step | None:
    if first is None:
        return second
    if second is None:
        return first

    def step(run: Run) -> None:
        _call_step(first, run)
        _call_step(second, run)

    return step
