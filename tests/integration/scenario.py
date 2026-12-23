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


class SuppressedFailureError(RuntimeError):
    """A resource suppressed a run's failure: the ones released after it saw none."""


@dataclass
class Run:
    """State shared by the steps of one scenario run.

    Steps register what they start on `resources`, which exits after teardown with
    the run's error, if any."""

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

    A teardown or release failure after an earlier failure is added as a note to it."""
    with tempfile.TemporaryDirectory(prefix="erm-") as workdir:
        run = Run(Path(workdir), ExitStack())
        try:
            _run_phases_then_teardown(scenario, run)
        except BaseException as error:
            _release_after(error, run)
            raise
        run.resources.close()


def _run_phases_then_teardown(scenario: Scenario, run: Run) -> None:
    try:
        for phase in PHASES:
            if phase != TEARDOWN:
                _run_phase(scenario, phase, run)
    except BaseException as error:
        _run_noting_failure(
            error, TEARDOWN, lambda: _run_phase(scenario, TEARDOWN, run)
        )
        raise
    _run_phase(scenario, TEARDOWN, run)


def _release_after(error: BaseException, run: Run) -> None:
    def release() -> None:
        # Exit rather than close, so that resources see the failure.
        if run.resources.__exit__(type(error), error, error.__traceback__):
            raise SuppressedFailureError("a resource suppressed this error")

    _run_noting_failure(error, "releasing resources", release)


def _run_noting_failure(
    error: BaseException, stage: str, action: Callable[[], object]
) -> None:
    try:
        action()
    except Exception as later_error:
        if later_error is not error:
            trace = traceback.format_exception(later_error, chain=False)
            error.add_note(f"{stage} failed too:\n" + "".join(trace))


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
