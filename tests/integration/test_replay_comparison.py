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
RESPONSE = Response(
    200, (("set-cookie", "a=1"), ("set-cookie", "b=2"), ("date", "then")), b"body"
)

# Each case: exchanges logged before the comparison, then the expected error text.
CASES: dict[str, tuple[list[Exchange], str | None]] = {
    "same response": (
        [
            Exchange(Mode.RECORD, COMPARED, RESPONSE),
            Exchange(Mode.REPLAY, COMPARED, RESPONSE),
        ],
        None,
    ),
    "only the date differs": (
        [
            Exchange(Mode.RECORD, COMPARED, RESPONSE),
            Exchange(
                Mode.REPLAY, COMPARED, replace(RESPONSE, headers=RESPONSE.headers[:2])
            ),
        ],
        None,
    ),
    "other requests differ": (
        [
            Exchange(Mode.RECORD, COMPARED, RESPONSE),
            Exchange(Mode.RECORD, OTHER, RESPONSE),
            Exchange(Mode.REPLAY, COMPARED, RESPONSE),
            Exchange(Mode.REPLAY, OTHER, replace(RESPONSE, status=404)),
        ],
        None,
    ),
    "status differs": (
        [
            Exchange(Mode.RECORD, COMPARED, RESPONSE),
            Exchange(Mode.REPLAY, COMPARED, replace(RESPONSE, status=404)),
        ],
        "response 0 has a different status",
    ),
    "header order differs": (
        [
            Exchange(Mode.RECORD, COMPARED, RESPONSE),
            Exchange(
                Mode.REPLAY, COMPARED, replace(RESPONSE, headers=RESPONSE.headers[::-1])
            ),
        ],
        "response 0 has a different headers",
    ),
    "body differs": (
        [
            Exchange(Mode.RECORD, COMPARED, RESPONSE),
            Exchange(Mode.REPLAY, COMPARED, replace(RESPONSE, body=b"other")),
        ],
        "response 0 has a different body",
    ),
    "nothing recorded": (
        [Exchange(Mode.REPLAY, COMPARED, RESPONSE)],
        "no response was recorded",
    ),
    "nothing at all": ([], "no response was recorded"),
    "one replay missing": (
        [
            Exchange(Mode.RECORD, COMPARED, RESPONSE),
            Exchange(Mode.RECORD, COMPARED, RESPONSE),
            Exchange(Mode.REPLAY, COMPARED, RESPONSE),
        ],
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
