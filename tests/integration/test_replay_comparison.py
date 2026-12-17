import unittest
from dataclasses import replace

from scenario import (
    Exchange,
    Mode,
    ReplayMismatchError,
    Request,
    Response,
    Run,
    Scenario,
    assert_replay_matches_recording,
    run_scenario,
)

COMPARED = Request("GET", "/compared", ident="compared")
OTHER = Request("GET", "/other", ident="other")
COOKIES = (("set-cookie", "a=1"), ("set-cookie", "b=2"))
DATE = ("date", "then")
RESPONSE = Response(200, (*COOKIES, DATE), b"body")
HEADERS_DIFFER = "response 0 has a different headers"


def record_then_replay(replayed: Response) -> list[Exchange]:
    """COMPARED answered with RESPONSE while recording, then `replayed`."""
    return [
        Exchange(Mode.RECORD, COMPARED, RESPONSE),
        Exchange(Mode.REPLAY, COMPARED, replayed),
    ]


def replay_with_headers(*headers: tuple[str, str]) -> list[Exchange]:
    return record_then_replay(replace(RESPONSE, headers=headers))


# Each case: exchanges logged before the comparison, then the expected error text.
CASES: dict[str, tuple[list[Exchange], str | None]] = {
    "same response": (record_then_replay(RESPONSE), None),
    "header names in another order": (replay_with_headers(DATE, *COOKIES), None),
    "other requests differ": (
        [
            *record_then_replay(RESPONSE),
            Exchange(Mode.RECORD, OTHER, RESPONSE),
            Exchange(Mode.REPLAY, OTHER, replace(RESPONSE, status=404)),
        ],
        None,
    ),
    "status differs": (
        record_then_replay(replace(RESPONSE, status=404)),
        "response 0 has a different status\nrecorded 200\nreplayed 404",
    ),
    "a later response differs": (
        [
            *record_then_replay(RESPONSE),
            *record_then_replay(replace(RESPONSE, body=b"")),
        ],
        "response 1 has a different body",
    ),
    "repeated values in another order": (
        replay_with_headers(*COOKIES[::-1], DATE),
        HEADERS_DIFFER,
    ),
    "header name case differs": (
        replay_with_headers(*COOKIES, ("Date", "then")),
        HEADERS_DIFFER,
    ),
    "date missing": (replay_with_headers(*COOKIES), HEADERS_DIFFER),
    "date differs": (replay_with_headers(*COOKIES, ("date", "now")), HEADERS_DIFFER),
    "body differs": (
        record_then_replay(replace(RESPONSE, body=b"other")),
        "response 0 has a different body",
    ),
    "nothing recorded": (
        [Exchange(Mode.REPLAY, COMPARED, RESPONSE)],
        "no response was recorded",
    ),
    "nothing at all": ([], "no response was recorded"),
    "one replay missing": (
        [Exchange(Mode.RECORD, COMPARED, RESPONSE), *record_then_replay(RESPONSE)],
        "recorded 2 responses but replayed 1",
    ),
}


class ReplayComparisonTest(unittest.TestCase):
    def test_compares_replayed_responses_with_recorded_ones(self) -> None:
        for name, (exchanges, error) in CASES.items():
            with self.subTest(case=name):

                def log_exchanges(run: Run) -> None:
                    run.exchanges.extend(exchanges)

                scenario = Scenario(
                    setup=log_exchanges,
                    post_launch_replay_requests=assert_replay_matches_recording(
                        COMPARED
                    ),
                )
                if error is None:
                    run_scenario(scenario)
                else:
                    with self.assertRaises(ReplayMismatchError) as raised:
                        run_scenario(scenario)
                    self.assertIn(error, str(raised.exception))


if __name__ == "__main__":
    unittest.main()
