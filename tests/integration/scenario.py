"""Run integration tests as scenarios: a fixed sequence of optional phases."""

import signal
import tempfile
import traceback
from collections.abc import Callable, Mapping
from contextlib import ExitStack
from dataclasses import dataclass, field, fields, replace
from enum import StrEnum
from http.server import BaseHTTPRequestHandler
from pathlib import Path

from erm_test_support import (
    ErmProcess,
    StatusCode,
    Url,
    erm,
    request,
    upstream,
    wait_for,
)

TEARDOWN = "teardown"
MISMATCH_EXCERPT_CHARS = 500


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
    upstream: Upstream | None = None
    erms: dict[Mode, ErmProcess] = field(default_factory=dict)
    exchanges: list[Exchange] = field(default_factory=list)

    @property
    def mock_dir(self) -> Path:
        return self.workdir / "mocks"

    def give_upstream(self) -> Upstream:
        if self.upstream is None:
            raise MissingResourceError("no step served an upstream")
        return self.upstream

    def give_erm(self, mode: Mode) -> ErmProcess:
        if mode not in self.erms:
            raise MissingResourceError(f"no step launched ERM in {mode} mode")
        return self.erms[mode]

    def give_responses(self, mode: Mode, *requests: Request) -> list[Response]:
        return [
            exchange.response
            for exchange in self.exchanges
            if exchange.mode is mode and exchange.request in requests
        ]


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


class Mode(StrEnum):
    """The ERM subcommand a process runs."""

    RECORD = "record"
    REPLAY = "replay"


class Format(StrEnum):
    """The file format ERM records exchanges in."""

    RON = "ron"
    JSON = "json"


class MissingResourceError(LookupError):
    """A step needs a resource that no earlier step started."""


class DuplicateResourceError(RuntimeError):
    """A step started a resource that is already running."""


class ErmExitError(AssertionError):
    """ERM exited with a non-zero status when stopped."""


class ReplayMismatchError(AssertionError):
    """Replay answered differently from the recording."""


class InvalidRoundTripError(ValueError):
    """A round trip needs at least one request, each with an ident to find its mock."""


@dataclass(frozen=True)
class Request:
    """An HTTP request for ERM; `ident` is sent as its `x-erm-id`."""

    method: str
    path: str
    ident: str | None = None
    headers: Mapping[str, str] = field(default_factory=dict)
    body: bytes | None = None


@dataclass(frozen=True)
class Response:
    """An HTTP response; `headers` keeps repeated names in received order."""

    status: StatusCode
    headers: tuple[tuple[str, str], ...]
    body: bytes


@dataclass(frozen=True)
class Exchange:
    """A request sent to ERM running in `mode`, and its response."""

    mode: Mode
    request: Request
    response: Response


@dataclass(frozen=True)
class Upstream:
    """A loopback HTTP server that a recording ERM forwards to."""

    url: Url
    resources: ExitStack

    def stop(self) -> None:
        self.resources.close()


def serve_upstream(handler: type[BaseHTTPRequestHandler]) -> Step:
    """Serve `handler` on loopback as the run's upstream."""

    def step(run: Run) -> None:
        resources = run.resources.enter_context(ExitStack())
        run.upstream = Upstream(resources.enter_context(upstream(handler)), resources)

    return step


def stop_upstream(run: Run) -> None:
    """Stop the run's upstream from accepting connections; open ones stay served."""
    run.give_upstream().stop()


def make_mock_dir(run: Run) -> None:
    """Create the run's mock dir, empty."""
    run.mock_dir.mkdir()


def launch_erm(mode: Mode, *args: str) -> Step:
    """Start ERM in `mode` with extra CLI `args`; recording forwards to the upstream."""

    def step(run: Run) -> None:
        running = run.erms.get(mode)
        if running is not None and running.process.poll() is None:
            raise DuplicateResourceError(f"ERM is already running in {mode} mode")
        destination = []
        if mode is Mode.RECORD:
            destination = ["--destination", run.give_upstream().url]
        process = erm(mode.value, run.mock_dir, *destination, *args)
        run.erms[mode] = run.resources.enter_context(process)

    return step


def stop_erm(mode: Mode, signum: int = signal.SIGTERM) -> Step:
    """Send `signum` to the ERM running in `mode` and require a zero exit status."""

    def step(run: Run) -> None:
        status = run.give_erm(mode).stop(signum)
        if status != 0:
            raise ErmExitError(f"ERM {mode} exited with status {status}")

    return step


def send(mode: Mode, *requests: Request) -> Step:
    """Send `requests` in order to the ERM running in `mode`, logging each exchange."""

    def step(run: Run) -> None:
        port = run.give_erm(mode).port
        for sent in requests:
            status, headers, body = request(
                port,
                sent.method,
                sent.path,
                x_erm_id=sent.ident,
                body=sent.body,
                headers=dict(sent.headers),
            )
            response = Response(status, tuple(headers.items()), body)
            run.exchanges.append(Exchange(mode, sent, response))

    return step


def wait_for_mocks(format: Format, *idents: str) -> Step:
    """Wait until the mock dir holds `<ident>.<format>` for each of `idents`."""

    def step(run: Run) -> None:
        for ident in idents:
            mock = run.mock_dir / f"{ident}.{format}"
            statuses = [
                exchange.response.status
                for exchange in run.exchanges
                if exchange.mode is Mode.RECORD and exchange.request.ident == ident
            ]
            timeout_message = (
                f"{mock.name} was never recorded; recording answered {statuses}"
            )
            wait_for(mock.is_file, timeout_message)

    return step


def assert_replay_matches_recording(*requests: Request) -> Step:
    """Require replay to answer `requests` as recording did, header names in any order.

    Without an upstream `Date`, ERM's server dates each response anew, so replay differs."""

    def step(run: Run) -> None:
        recorded = run.give_responses(Mode.RECORD, *requests)
        replayed = run.give_responses(Mode.REPLAY, *requests)
        if not recorded:
            raise ReplayMismatchError("no response was recorded")
        if len(replayed) != len(recorded):
            raise ReplayMismatchError(
                f"recorded {len(recorded)} responses but replayed {len(replayed)}"
            )
        for index, pair in enumerate(zip(recorded, replayed, strict=True)):
            expected, actual = (_sort_header_names(r) for r in pair)
            for part in fields(Response):
                wanted, got = getattr(expected, part.name), getattr(actual, part.name)
                if wanted != got:
                    raise ReplayMismatchError(
                        f"response {index} has a different {part.name}\n"
                        f"recorded {wanted!r:.{MISMATCH_EXCERPT_CHARS}}\n"
                        f"replayed {got!r:.{MISMATCH_EXCERPT_CHARS}}"
                    )

    return step


def _sort_header_names(response: Response) -> Response:
    # The sort is stable, so each name keeps its values in order.
    headers = sorted(response.headers, key=lambda header: header[0])
    return replace(response, headers=tuple(headers))


def upstream_until_replay(handler: type[BaseHTTPRequestHandler]) -> Scenario:
    """Serve `handler` as the upstream until recording stops, so replay runs offline."""
    return Scenario(
        setup=serve_upstream(handler), post_stop_recording_erm=stop_upstream
    )


def recorder(format: Format, *, signum: int = signal.SIGTERM) -> Scenario:
    """Launch a recording ERM, then stop it with `signum`."""
    return Scenario(
        launch_erm_record=launch_erm(Mode.RECORD, "--format", format),
        stop_recording_erm=stop_erm(Mode.RECORD, signum),
    )


def replayer(format: Format, *, signum: int = signal.SIGTERM) -> Scenario:
    """Launch a replaying ERM, then stop it with `signum`."""
    return Scenario(
        launch_erm_replay=launch_erm(Mode.REPLAY, "--format", format),
        stop_replaying_erm=stop_erm(Mode.REPLAY, signum),
    )


def round_trip(format: Format, *requests: Request) -> Scenario:
    """Send `requests` while recording, wait for their mocks, resend them while replaying,
    and compare the responses."""
    idents = [sent.ident for sent in requests if sent.ident]
    if not requests or len(idents) != len(requests):
        raise InvalidRoundTripError(f"cannot round trip {requests!r}")
    return Scenario(
        launch_record_requests=send(Mode.RECORD, *requests),
        post_launch_record_requests=wait_for_mocks(format, *idents),
        launch_replay_requests=send(Mode.REPLAY, *requests),
        post_launch_replay_requests=assert_replay_matches_recording(*requests),
    )
