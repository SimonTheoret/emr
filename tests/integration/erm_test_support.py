"""Run ERM and test upstreams on loopback."""

from typing import Literal

import os
import signal
import socket
import subprocess
import tempfile
import threading
import time
import traceback
from collections.abc import Callable, Iterator
from contextlib import AbstractContextManager, ExitStack, contextmanager
from dataclasses import dataclass, field
from http.client import HTTPConnection, HTTPMessage
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

FORMATS = ("ron", "json")
TIMEOUT = 5
LOOPBACK = "127.0.0.1"

type Port = int
type Url = str
type StatusCode = int
type ExitStatus = int
type Log = str
type RawResponse = tuple[StatusCode, HTTPMessage, bytes]


def wait_for[T](
    predicate: Callable[[], T], timeout_message: str, timeout: float = TIMEOUT
) -> T:
    deadline = time.monotonic() + timeout
    while True:
        result = predicate()
        if result:
            return result
        if time.monotonic() >= deadline:
            raise AssertionError(timeout_message)
        time.sleep(0.02)


def request(
    port: Port,
    method: str,
    path: str,
    *,
    x_erm_id: str | None = None,
    body: bytes | None = None,
    headers: dict[str, str] | None = None,
) -> RawResponse:
    headers = dict(headers or {})
    if x_erm_id is not None:
        headers["x-erm-id"] = x_erm_id
    client = HTTPConnection(LOOPBACK, port, timeout=TIMEOUT)
    try:
        client.request(method, path, body=body, headers=headers)
        response = client.getresponse()
        return response.status, response.headers, response.read()
    finally:
        client.close()


@contextmanager
def upstream(handler: type[BaseHTTPRequestHandler]) -> Iterator[Url]:
    with ThreadingHTTPServer((LOOPBACK, 0), handler) as server:
        thread = threading.Thread(
            target=server.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True
        )
        thread.start()
        try:
            yield f"http://{LOOPBACK}:{server.server_port}"
        finally:
            server.shutdown()
            thread.join()


@dataclass
class ErmProcess:
    port: Port
    process: subprocess.Popen[bytes]
    log_path: Path
    _closed_logs: Log | None = field(default=None, init=False, repr=False)

    def logs(self) -> Log:
        if self._closed_logs is not None:
            return self._closed_logs
        return self.log_path.read_text(errors="replace")

    def stop(self, signum: int = signal.SIGTERM) -> ExitStatus:
        if self.process.poll() is None:
            self.process.send_signal(signum)
        return self.process.wait(timeout=TIMEOUT)

    def cleanup(self, *, check_exit: bool) -> None:
        try:
            status = self.stop()
        except subprocess.TimeoutExpired as error:
            self.process.kill()
            self.process.wait(timeout=TIMEOUT)
            raise AssertionError(
                f"ERM did not stop after SIGTERM\n{self.logs()}"
            ) from error
        if check_exit and status != 0:
            raise AssertionError(f"ERM exited with status {status}\n{self.logs()}")

    def is_ready(self) -> bool:
        if self.process.poll() is not None:
            raise AssertionError(
                f"ERM exited with status {self.process.returncode} before readiness"
            )
        try:
            return request(self.port, "GET", "/__health")[0] == 200
        except OSError:
            return False


@contextmanager
def erm(
    mode: Literal["record", "replay"],
    mock_dir: Path,
    *args: str,
    ready: bool = True,
    check_exit: bool = True,
    env: dict[str, str] | None = None,
) -> Iterator[ErmProcess]:
    binary = Path(os.environ.get("ERM_BINARY", "target/debug/erm")).resolve()
    child_env = {
        **os.environ,
        "NO_PROXY": LOOPBACK,
        "no_proxy": LOOPBACK,
        "RUST_LOG": "info",
        **(env or {}),
    }
    with tempfile.TemporaryDirectory(prefix="erm-test-") as temporary:
        log_path = Path(temporary, "erm.log")
        with socket.socket() as reservation:
            reservation.bind((LOOPBACK, 0))
            port = reservation.getsockname()[1]
        with log_path.open("wb") as output:
            process = subprocess.Popen(
                [binary, mode, "--mock-dir", mock_dir, "--port", str(port), *args],
                env=child_env,
                stdout=output,
                stderr=subprocess.STDOUT,
            )
        child = ErmProcess(port, process, log_path)
        try:
            if ready:
                wait_for(child.is_ready, f"ERM did not become ready on port {port}")
            yield child
        except BaseException as error:
            try:
                child.cleanup(check_exit=False)
            except AssertionError as cleanup_error:
                error.add_note(str(cleanup_error))
            error.add_note(f"ERM process log:\n{child.logs()}")
            raise
        else:
            child.cleanup(check_exit=ready and check_exit)
        finally:
            child._closed_logs = child.logs()


type ProcessStep = Callable[[ErmProcess], None]
type Phase = Callable[[], None]


@dataclass(frozen=True)
class ProcessSteps:
    """A scenario phase around the ERM process that `launch` starts."""

    launch: Callable[[], AbstractContextManager[ErmProcess]]
    post_launch: ProcessStep | None = None
    requests: ProcessStep | None = None
    post_requests: ProcessStep | None = None
    stop: ProcessStep | None = None
    post_stop: ProcessStep | None = None

    def __call__(self) -> None:
        with self.launch() as process:
            for step in (
                self.post_launch,
                self.requests,
                self.post_requests,
                self.stop,
            ):
                if step is not None:
                    step(process)
        if self.post_stop is not None:
            self.post_stop(process)


def run_scenario(
    *,
    setup: Callable[[ExitStack], None] | None = None,
    record: Phase | None = None,
    replay: Phase | None = None,
    teardown: Callable[[], None] | None = None,
) -> None:
    resources = ExitStack()

    def run_teardown(_: BaseException) -> None:
        if teardown is not None:
            teardown()

    def release_resources(failure: BaseException) -> None:
        resources.__exit__(type(failure), failure, failure.__traceback__)

    try:
        if setup is not None:
            setup(resources)
        for phase in (record, replay):
            if phase is not None:
                phase()
    except BaseException as failure:
        _note_failures(failure, run_teardown, release_resources)
        raise
    try:
        if teardown is not None:
            teardown()
    except BaseException as failure:
        _note_failures(failure, release_resources)
        raise
    resources.close()


def _note_failures(
    failure: BaseException, *cleanups: Callable[[BaseException], None]
) -> None:
    """Run each cleanup while `failure` is handled, noting each cleanup failure on it."""
    for cleanup in cleanups:
        try:
            cleanup(failure)
        except BaseException as error:
            _detach(error, failure)
            failure.add_note(
                "Cleanup also failed:\n" + "".join(traceback.format_exception(error))
            )


def _detach(error: BaseException, failure: BaseException) -> None:
    """Hide `failure`, which `error` was raised while handling, from its report."""
    link: BaseException | None = error
    while link is not None:
        if link.__cause__ is not None:
            link = link.__cause__
        elif link.__suppress_context__:
            return
        elif link.__context__ is failure:
            link.__suppress_context__ = True
            return
        else:
            link = link.__context__
