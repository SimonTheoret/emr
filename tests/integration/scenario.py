"""Run integration tests as scenarios: a typed chain of phases.

Each phase takes the state that the previous one returned, so a type checker rejects a
step in the wrong phase."""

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
    Port,
    StatusCode,
    Url,
    erm,
    request,
    upstream,
    wait_for,
)

MISMATCH_EXCERPT_CHARS = 500


class SuppressedFailureError(RuntimeError):
    """A resource suppressed a run's failure: the ones released after it saw none."""


class ErmExitError(AssertionError):
    """ERM exited with a non-zero status when stopped."""


class ReplayMismatchError(AssertionError):
    """Replay answered differently from the recording."""


class InvalidRoundTripError(ValueError):
    """A round trip needs at least one request, each with an ident to find its mock."""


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


# An action that takes a run from one state to the next.
type Step[Before, After] = Callable[[Before], After]
# An action between two steps, which keeps the kind of state.
type PostStep[S] = Step[S, S]


def identity[S](state: S) -> S:
    return state


def ignore(_state: object) -> None:
    pass


def chain[A, B, C](first: Step[A, B], second: Step[B, C]) -> Step[A, C]:
    """Run `first`, then `second` on its result."""
    return lambda state: second(first(state))


@dataclass(frozen=True, kw_only=True)
class Scenario[
    SetUp,
    RecorderUp,
    RecordSent,
    RecorderDown,
    ReplayerUp,
    ReplaySent,
    ReplayerDown,
]:
    """The step of each phase, in order; each takes what the previous one returned.

    The type parameters are the states between the main phases, so a test may use its
    own. `ErmScenario` has a default for every phase. Teardown always runs, on the last
    state reached."""

    setup: Step[Run, SetUp]
    launch_erm_record: Step[SetUp, RecorderUp]
    post_launch_erm_record: PostStep[RecorderUp] = identity
    launch_record_requests: Step[RecorderUp, RecordSent]
    post_launch_record_requests: PostStep[RecordSent] = identity
    stop_recording_erm: Step[RecordSent, RecorderDown]
    post_stop_recording_erm: PostStep[RecorderDown] = identity
    launch_erm_replay: Step[RecorderDown, ReplayerUp]
    post_launch_erm_replay: PostStep[ReplayerUp] = identity
    launch_replay_requests: Step[ReplayerUp, ReplaySent]
    post_launch_replay_requests: PostStep[ReplaySent] = identity
    stop_replaying_erm: Step[ReplaySent, ReplayerDown]
    post_stop_replaying_erm: PostStep[ReplayerDown] = identity
    teardown: Step[
        Run
        | SetUp
        | RecorderUp
        | RecordSent
        | RecorderDown
        | ReplayerUp
        | ReplaySent
        | ReplayerDown,
        None,
    ] = ignore

    def run_phases_then_teardown(self, run: Run) -> None:
        reached: (
            Run
            | SetUp
            | RecorderUp
            | RecordSent
            | RecorderDown
            | ReplayerUp
            | ReplaySent
            | ReplayerDown
        ) = run

        def teardown() -> None:
            _run_phase("teardown", self.teardown, reached)

        try:
            reached = ready = _run_phase("setup", self.setup, run)
            reached = recording = _run_phase(
                "launch_erm_record", self.launch_erm_record, ready
            )
            reached = recording = _run_phase(
                "post_launch_erm_record", self.post_launch_erm_record, recording
            )
            reached = recorded = _run_phase(
                "launch_record_requests", self.launch_record_requests, recording
            )
            reached = recorded = _run_phase(
                "post_launch_record_requests",
                self.post_launch_record_requests,
                recorded,
            )
            reached = stopped = _run_phase(
                "stop_recording_erm", self.stop_recording_erm, recorded
            )
            reached = stopped = _run_phase(
                "post_stop_recording_erm", self.post_stop_recording_erm, stopped
            )
            reached = replaying = _run_phase(
                "launch_erm_replay", self.launch_erm_replay, stopped
            )
            reached = replaying = _run_phase(
                "post_launch_erm_replay", self.post_launch_erm_replay, replaying
            )
            reached = replayed = _run_phase(
                "launch_replay_requests", self.launch_replay_requests, replaying
            )
            reached = replayed = _run_phase(
                "post_launch_replay_requests",
                self.post_launch_replay_requests,
                replayed,
            )
            reached = finished = _run_phase(
                "stop_replaying_erm", self.stop_replaying_erm, replayed
            )
            reached = _run_phase(
                "post_stop_replaying_erm", self.post_stop_replaying_erm, finished
            )
        except BaseException as error:
            _run_noting_failure(error, "teardown", teardown)
            raise
        teardown()


def run_scenario[
    SetUp,
    RecorderUp,
    RecordSent,
    RecorderDown,
    ReplayerUp,
    ReplaySent,
    ReplayerDown,
](
    scenario: Scenario[
        SetUp,
        RecorderUp,
        RecordSent,
        RecorderDown,
        ReplayerUp,
        ReplaySent,
        ReplayerDown,
    ],
) -> None:
    """Run every phase in a private workdir, then release the run's resources.

    A teardown or release failure after an earlier failure is added as a note to it."""
    with tempfile.TemporaryDirectory(prefix="erm-") as workdir:
        run = Run(Path(workdir), ExitStack())
        try:
            scenario.run_phases_then_teardown(run)
        except BaseException as error:
            _release_after(error, run)
            raise
        run.resources.close()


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


def replay_recorded_requests(replaying: Replaying) -> Replayed:
    """Send the recorded requests again, in order, to the replaying ERM."""
    recorded = (exchange.request for exchange in replaying.recorded)
    return replay_requests(*recorded)(replaying)


def stop_replayer(signum: int = signal.SIGTERM) -> Step[Replayed, ReplayStopped]:
    """Send `signum` to the replaying ERM and require a zero exit status."""

    def step(state: Replayed) -> ReplayStopped:
        _stop(state.erm, signum)
        return ReplayStopped(state.run, state.recorded, state.replayed)

    return step


def assert_replay_matches_recording(state: Replayed) -> Replayed:
    """Require replay to answer as recording did, header names in any order.

    Without an upstream `Date`, ERM's server dates each response anew, so replay differs."""
    if not state.recorded:
        raise ReplayMismatchError("no response was recorded")
    if len(state.replayed) != len(state.recorded):
        raise ReplayMismatchError(
            f"recorded {len(state.recorded)} responses but replayed {len(state.replayed)}"
        )
    for index, pair in enumerate(zip(state.recorded, state.replayed, strict=True)):
        expected, actual = (_sort_header_names(exchange.response) for exchange in pair)
        for part in fields(Response):
            wanted, got = getattr(expected, part.name), getattr(actual, part.name)
            if wanted != got:
                raise ReplayMismatchError(
                    f"response {index} has a different {part.name}\n"
                    f"recorded {wanted!r:.{MISMATCH_EXCERPT_CHARS}}\n"
                    f"replayed {got!r:.{MISMATCH_EXCERPT_CHARS}}"
                )
    return state


def _sort_header_names(response: Response) -> Response:
    # The sort is stable, so each name keeps its values in order.
    headers = sorted(response.headers, key=lambda header: header[0])
    return replace(response, headers=tuple(headers))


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


class Echo(BaseHTTPRequestHandler):
    """Answers each request with its own body."""

    protocol_version = "HTTP/1.1"

    def do_GET(self) -> None:
        body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    do_POST = do_PUT = do_PATCH = do_DELETE = do_GET

    def log_message(self, format: str, *args: object) -> None:
        pass


DEFAULT_REQUEST = Request("POST", "/", ident="default", body=b"default")


@dataclass(frozen=True, kw_only=True)
class ErmScenario(
    Scenario[
        Ready, Recording, Recorded, RecordingStopped, Replaying, Replayed, ReplayStopped
    ]
):
    """A scenario over the states defined here, with a default step for every phase.

    By default it records `DEFAULT_REQUEST` against `Echo`, then replays what it recorded."""

    setup: Step[Run, Ready] = serve_upstream(Echo)
    launch_erm_record: Step[Ready, Recording] = launch_recorder()
    launch_record_requests: Step[Recording, Recorded] = record_requests(DEFAULT_REQUEST)
    stop_recording_erm: Step[Recorded, RecordingStopped] = stop_recorder()
    launch_erm_replay: Step[RecordingStopped, Replaying] = launch_replayer()
    launch_replay_requests: Step[Replaying, Replayed] = replay_recorded_requests
    stop_replaying_erm: Step[Replayed, ReplayStopped] = stop_replayer()


def offline_round_trip(
    handler: type[BaseHTTPRequestHandler],
    format: Format,
    *requests: Request,
    check_recording: PostStep[Recorded] = identity,
) -> ErmScenario:
    """Record `requests` against `handler`, stop it, then replay them and compare.

    `check_recording` runs once the mocks are written, while ERM still records."""
    idents = [sent.ident for sent in requests if sent.ident]
    if not requests or len(idents) != len(requests):
        raise InvalidRoundTripError(f"cannot round trip {requests!r}")
    return ErmScenario(
        setup=serve_upstream(handler),
        launch_erm_record=launch_recorder("--format", format),
        launch_record_requests=record_requests(*requests),
        post_launch_record_requests=chain(
            wait_for_mocks(format, *idents), check_recording
        ),
        post_stop_recording_erm=stop_upstream,
        launch_erm_replay=launch_replayer("--format", format),
        post_launch_replay_requests=assert_replay_matches_recording,
    )
