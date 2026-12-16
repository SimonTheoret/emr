"""Replay startup and fixture isolation through the ERM executable."""

import unittest
from http.server import BaseHTTPRequestHandler
from pathlib import Path
from tempfile import TemporaryDirectory

from erm_test_support import FORMATS, erm, request, upstream, wait_for


class EchoPath(BaseHTTPRequestHandler):
    def do_GET(self):
        body = self.path.encode("ascii")
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, format, *args):
        pass


class ReplayStartup(unittest.TestCase):
    def record_fixture(self, directory, format, path):
        with upstream(EchoPath) as destination:
            args = ("--destination", destination, "--format", format)
            with erm("record", directory, *args) as recorder:
                status, _, body = request(recorder.port, "GET", path, ident="exchange")
                self.assertEqual((status, body), (200, path.encode("ascii")))
                fixture = directory / f"exchange.{format}"
                wait_for(fixture.is_file, f"recording did not appear at {fixture}")
        return fixture

    def assert_served(self, proxy, path):
        status, _, body = request(proxy.port, "GET", "/lookup", ident="exchange")
        self.assertEqual((status, body), (200, path.encode("ascii")))

    def test_recursive_load_is_a_snapshot(self):
        for format in FORMATS:
            with self.subTest(format=format), TemporaryDirectory() as temporary:
                root = Path(temporary)
                fixtures = root / "fixtures"
                nested = fixtures / "group" / "nested"
                nested.mkdir(parents=True)
                original = self.record_fixture(root / "original", format, "/original")
                replacement = self.record_fixture(root / "replacement", format, "/replacement")
                live = original.rename(nested / original.name)
                live.with_suffix(f".{format}.tmp").write_text("interrupted write", encoding="utf-8")
                other_format = "json" if format == "ron" else "ron"
                (fixtures / f"exchange.{other_format}").write_text("wrong format", encoding="utf-8")

                with erm("replay", fixtures, "--format", format) as replay:
                    self.assert_served(replay, "/original")
                    replacement.replace(live)
                    self.assert_served(replay, "/original")

                with erm("replay", fixtures, "--format", format) as replay:
                    self.assert_served(replay, "/replacement")

    def test_corrupt_fixtures_are_reported_together_before_serving(self):
        for format in FORMATS:
            with self.subTest(format=format), TemporaryDirectory() as temporary:
                root = Path(temporary)
                fixtures = root / "fixtures"
                nested = fixtures / "nested"
                nested.mkdir(parents=True)
                valid = self.record_fixture(root / "recorded", format, "/original")
                mismatched = valid.rename(nested / f"renamed.{format}")
                malformed = fixtures / f"truncated.{format}"
                malformed.write_bytes(mismatched.read_bytes()[:1])

                with erm("replay", fixtures, "--format", format, ready=False) as replay:

                    def startup_resolved():
                        if replay.process.poll() is not None:
                            return True
                        try:
                            return request(replay.port, "GET", "/__health")[0] == 200
                        except OSError:
                            return False

                    wait_for(startup_resolved, "replay neither listened nor rejected its fixtures")
                    log = replay.logs()
                    self.assertGreater(replay.process.returncode or 0, 0, log)
                    self.assertIn(str(malformed.resolve()), log)
                    self.assertIn(str(mismatched.resolve()), log)
                    self.assertIn("could not deserialize", log)
                    self.assertIn(f'expected filename: "exchange.{format}"', log)

    def test_missing_or_empty_directory_starts_with_no_exchanges(self):
        for format in FORMATS:
            for create_directory in (False, True):
                with (
                    self.subTest(format=format, create_directory=create_directory),
                    TemporaryDirectory() as temporary,
                ):
                    fixtures = Path(temporary) / "fixtures"
                    if create_directory:
                        fixtures.mkdir()

                    with erm("replay", fixtures, "--format", format) as replay:
                        status, _, _ = request(replay.port, "GET", "/lookup", ident="exchange")
                        self.assertEqual(status, 404)
                        self.assertIn("No exchanges found", replay.logs())
                    self.assertEqual(fixtures.exists(), create_directory)
