# Integration tests

`cargo test --all-features --test integration` runs these tests in parallel against the `erm`
binary that cargo builds for them. They need Unix, since they stop ERM with signals.

## Writing a test

Chain the steps in `harness/scenario.rs`; `run_offline_round_trip` in `harness/round_trip.rs`
shows a whole chain, from recording to replay. For a step of your own, use a state's fields, as
`graceful_shutdown.rs` does with `Recording`.
