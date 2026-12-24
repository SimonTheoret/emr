import re
import tempfile
import unittest
from http.server import BaseHTTPRequestHandler
from pathlib import Path

from erm_test_support import erm, request, upstream, wait_for

# Recording one exchange logs the request and the written exchange at info.
BINARY = "erm::serve"
RECORD = "erm_record::storage::fs_recorder"
TARGETS = (BINARY, RECORD)


class Hello(BaseHTTPRequestHandler):
    def do_GET(self) -> None:
        body = b"hello"
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, format: str, *args: object) -> None:
        pass


def give_logged_targets(rust_log: str) -> set[str]:
    """Records one exchange and returns the TARGETS that logged at info."""
    with tempfile.TemporaryDirectory() as temporary:
        mocks = Path(temporary, "mocks")
        with upstream(Hello) as destination:
            with erm(
                "record",
                mocks,
                "--destination",
                destination,
                "--style",
                "compact",
                env={"RUST_LOG": rust_log, "NO_COLOR": "1"},
            ) as recorder:
                request(recorder.port, "GET", "/", x_erm_id="hello")
                wait_for((mocks / "hello.ron").is_file, "ERM never wrote the exchange")
                recorder.stop()
                logs = recorder.logs()
    # Compact lines read "<time>  INFO <spans>: <target>: <message>"; spans are optional.
    return {
        target
        for target in TARGETS
        if re.search(rf" INFO (\S+: )?{re.escape(target)}: ", logs)
    }


class LogLevelsTest(unittest.TestCase):
    def test_workspace_crates_share_a_level_unless_a_directive_names_them(self) -> None:
        for rust_log, expected in (
            ("warn", set()),
            ("warn,erm_record=info", {RECORD}),
            ("erm=warn", {RECORD}),
            ("erm_replay=debug", set(TARGETS)),
            ("hyper=debug", set(TARGETS)),
        ):
            with self.subTest(rust_log=rust_log):
                self.assertEqual(give_logged_targets(rust_log), expected)
