"""Run integration tests as scenarios: a typed chain of phases.

Each phase takes the state that the previous one returned, so a type checker rejects a
step in the wrong phase."""

import signal
import tempfile
import traceback
from collections.abc import Callable, Mapping
from contextlib import ExitStack
from dataclasses import dataclass, field
from enum import StrEnum
from http.server import BaseHTTPRequestHandler
from pathlib import Path

from erm_test_support import (
    ErmProcess,
    Port,
    StatusCode,
    Url,
    erm,
    request,
    upstream,
    wait_for,
)


class SuppressedFailureError(RuntimeError):
    """A resource suppressed a run's failure: the ones released after it saw none."""


class ErmExitError(AssertionError):
    """ERM exited with a non-zero status when stopped."""


class Format(StrEnum):
    """The file format ERM records exchanges in."""

    RON = "ron"
    JSON = "json"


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
    """A request sent to ERM, and its response."""

    request: Request
    response: Response


@dataclass(frozen=True)
class Upstream:
    """A loopback HTTP server that a recording ERM forwards to."""

    url: Url
    resources: ExitStack

    def stop(self) -> None:
        self.resources.close()


@dataclass(frozen=True)
class Run:
    """What every phase of one scenario run shares; the input of `setup`.

    Steps register what they start on `resources`, which exits after teardown with
    the run's error, if any."""

    workdir: Path
    resources: ExitStack

    @property
    def mock_dir(self) -> Path:
        return self.workdir / "mocks"


@dataclass(frozen=True)
class Ready:
    """The upstream is up."""

    run: Run
    upstream: Upstream


@dataclass(frozen=True)
class Recording:
    """ERM is recording."""

    run: Run
    upstream: Upstream
    erm: ErmProcess


@dataclass(frozen=True)
class Recorded:
    """The recording ERM has answered every request and still runs."""

    run: Run
    upstream: Upstream
    erm: ErmProcess
    recorded: tuple[Exchange, ...]


@dataclass(frozen=True)
class RecordingStopped:
    """The recording ERM has exited."""

    run: Run
    upstream: Upstream
    recorded: tuple[Exchange, ...]


@dataclass(frozen=True)
class Replaying:
    """ERM is replaying."""

    run: Run
    erm: ErmProcess
    recorded: tuple[Exchange, ...]


@dataclass(frozen=True)
class Replayed:
    """The replaying ERM has answered every request and still runs."""

    run: Run
    erm: ErmProcess
    recorded: tuple[Exchange, ...]
    replayed: tuple[Exchange, ...]


@dataclass(frozen=True)
class ReplayStopped:
    """The replaying ERM has exited."""

    run: Run
    recorded: tuple[Exchange, ...]
    replayed: tuple[Exchange, ...]


type State = (
    Run
    | Ready
    | Recording
    | Recorded
    | RecordingStopped
    | Replaying
    | Replayed
    | ReplayStopped
)

# An action that takes a run from one state to the next.
type Step[Before, After] = Callable[[Before], After]
# An action between two steps, which keeps the kind of state.
type PostStep[S] = Step[S, S]


def identity[S](state: S) -> S:
    return state


def ignore(_state: State) -> None:
    pass


def chain[A, B, C](first: Step[A, B], second: Step[B, C]) -> Step[A, C]:
    """Run `first`, then `second` on its result."""
    return lambda state: second(first(state))


@dataclass(frozen=True, kw_only=True)
class Scenario:
    """The step of each phase, in order; each takes what the previous one returned.

    Teardown always runs, on the last state reached."""

    setup: Step[Run, Ready]
    launch_erm_record: Step[Ready, Recording]
    post_launch_erm_record: PostStep[Recording] = identity
    launch_record_requests: Step[Recording, Recorded]
    post_launch_record_requests: PostStep[Recorded] = identity
    stop_recording_erm: Step[Recorded, RecordingStopped]
    post_stop_recording_erm: PostStep[RecordingStopped] = identity
    launch_erm_replay: Step[RecordingStopped, Replaying]
    post_launch_erm_replay: PostStep[Replaying] = identity
    launch_replay_requests: Step[Replaying, Replayed]
    post_launch_replay_requests: PostStep[Replayed] = identity
    stop_replaying_erm: Step[Replayed, ReplayStopped]
    post_stop_replaying_erm: PostStep[ReplayStopped] = identity
    teardown: Step[State, None] = ignore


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
    progress = _Progress(run)

    def teardown() -> None:
        _run_phase("teardown", scenario.teardown, progress.reached)

    try:
        _run_phases(scenario, run, progress)
    except BaseException as error:
        _run_noting_failure(error, "teardown", teardown)
        raise
    teardown()


@dataclass
class _Progress:
    """The last state a run reached."""

    reached: State

    def advance[Before, After: State](
        self, phase: str, step: Step[Before, After], state: Before
    ) -> After:
        after = _run_phase(phase, step, state)
        self.reached = after
        return after


def _run_phases(s: Scenario, run: Run, progress: _Progress) -> None:
    advance = progress.advance
    ready = advance("setup", s.setup, run)

    recording = advance("launch_erm_record", s.launch_erm_record, ready)
    recording = advance("post_launch_erm_record", s.post_launch_erm_record, recording)
    recorded = advance("launch_record_requests", s.launch_record_requests, recording)
    recorded = advance(
        "post_launch_record_requests", s.post_launch_record_requests, recorded
    )
    stopped = advance("stop_recording_erm", s.stop_recording_erm, recorded)
    stopped = advance("post_stop_recording_erm", s.post_stop_recording_erm, stopped)

    replaying = advance("launch_erm_replay", s.launch_erm_replay, stopped)
    replaying = advance("post_launch_erm_replay", s.post_launch_erm_replay, replaying)
    replayed = advance("launch_replay_requests", s.launch_replay_requests, replaying)
    replayed = advance(
        "post_launch_replay_requests", s.post_launch_replay_requests, replayed
    )
    finished = advance("stop_replaying_erm", s.stop_replaying_erm, replayed)
    advance("post_stop_replaying_erm", s.post_stop_replaying_erm, finished)


def _run_phase[Before, After](
    phase: str, step: Step[Before, After], state: Before
) -> After:
    try:
        return step(state)
    except BaseException as error:
        error.add_note(f"in scenario phase {phase}")
        raise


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


def serve_upstream(handler: type[BaseHTTPRequestHandler]) -> Step[Run, Ready]:
    """Serve `handler` on loopback as the run's upstream."""

    def step(run: Run) -> Ready:
        resources = run.resources.enter_context(ExitStack())
        url = resources.enter_context(upstream(handler))
        return Ready(run, Upstream(url, resources))

    return step


def launch_recorder(*args: str) -> Step[Ready, Recording]:
    """Start ERM recording from the upstream, with extra CLI `args`."""

    def step(ready: Ready) -> Recording:
        run = ready.run
        process = erm(
            "record", run.mock_dir, "--destination", ready.upstream.url, *args
        )
        return Recording(run, ready.upstream, run.resources.enter_context(process))

    return step


def record_requests(*requests: Request) -> Step[Recording, Recorded]:
    """Send `requests` in order to the recording ERM."""

    def step(recording: Recording) -> Recorded:
        exchanges = _send(recording.erm.port, requests)
        return Recorded(recording.run, recording.upstream, recording.erm, exchanges)

    return step


def wait_for_mocks(format: Format, *idents: str) -> PostStep[Recorded]:
    """Wait until the mock dir holds `<ident>.<format>` for each of `idents`."""

    def step(state: Recorded) -> Recorded:
        for ident in idents:
            mock = state.run.mock_dir / f"{ident}.{format}"
            statuses = [
                exchange.response.status
                for exchange in state.recorded
                if exchange.request.ident == ident
            ]
            timeout_message = (
                f"{mock.name} was never recorded; recording answered {statuses}"
            )
            wait_for(mock.is_file, timeout_message)
        return state

    return step


def stop_recorder(signum: int = signal.SIGTERM) -> Step[Recorded, RecordingStopped]:
    """Send `signum` to the recording ERM and require a zero exit status."""

    def step(state: Recorded) -> RecordingStopped:
        _stop(state.erm, signum)
        return RecordingStopped(state.run, state.upstream, state.recorded)

    return step


def stop_upstream(state: RecordingStopped) -> RecordingStopped:
    """Stop the upstream from accepting connections; open ones stay served."""
    state.upstream.stop()
    return state


def launch_replayer(*args: str) -> Step[RecordingStopped, Replaying]:
    """Start ERM replaying the recorded mocks, with extra CLI `args`."""

    def step(state: RecordingStopped) -> Replaying:
        process = erm("replay", state.run.mock_dir, *args)
        launched = state.run.resources.enter_context(process)
        return Replaying(state.run, launched, state.recorded)

    return step


def replay_requests(*requests: Request) -> Step[Replaying, Replayed]:
    """Send `requests` in order to the replaying ERM."""

    def step(replaying: Replaying) -> Replayed:
        exchanges = _send(replaying.erm.port, requests)
        return Replayed(replaying.run, replaying.erm, replaying.recorded, exchanges)

    return step


def stop_replayer(signum: int = signal.SIGTERM) -> Step[Replayed, ReplayStopped]:
    """Send `signum` to the replaying ERM and require a zero exit status."""

    def step(state: Replayed) -> ReplayStopped:
        _stop(state.erm, signum)
        return ReplayStopped(state.run, state.recorded, state.replayed)

    return step


def _send(port: Port, requests: tuple[Request, ...]) -> tuple[Exchange, ...]:
    return tuple(Exchange(sent, _send_one(port, sent)) for sent in requests)


def _send_one(port: Port, sent: Request) -> Response:
    status, headers, body = request(
        port,
        sent.method,
        sent.path,
        x_erm_id=sent.ident,
        body=sent.body,
        headers=dict(sent.headers),
    )
    return Response(status, tuple(headers.items()), body)


def _stop(process: ErmProcess, signum: int) -> None:
    status = process.stop(signum)
    if status != 0:
        raise ErmExitError(f"ERM exited with status {status}\n{process.logs()}")
