# Integration tests

Run the CI process check against the Nix package on x86-64 Linux. Use
`aarch64-linux` in the output path on ARM Linux.

```sh
nix build --no-link --print-build-logs .#checks.x86_64-linux.process-integration
```

These commands run the suite against a local debug build. `nix develop` provides Python 3.15.

```sh
cargo build --locked --all-features
ERM_BINARY=target/debug/erm python3 -m unittest discover -v -s tests/integration
```

The suite uses the real ERM executable, loopback HTTP, and private temporary directories.

`nix build .#checks.<system>.python-lint` runs ruff and ty on every Python script.

## Writing a test

A test is a `Scenario` from `scenario.py`: one step for each phase, in order. A step takes the
state that the previous one returned, so `ty` rejects a step in the wrong phase. Each `post_` step
returns the type it takes and does nothing by default. `teardown` always runs, on the last state
reached.

`offline_round_trip` records requests, stops the upstream, replays them and compares the answers:

```python
run_scenario(
    offline_round_trip(
        Handler,
        Format.JSON,
        Request("GET", "/path", ident="some-id"),
        check_recording=check_recording,
    )
)
```

To change other phases, build an `ErmScenario`. Every phase has a default: it records one request
against an echo upstream, then replays what it recorded. Pass only the steps that differ, and use
`chain` to run two in one phase:

```python
run_scenario(ErmScenario(post_launch_erm_replay=check_startup))
```

Avoid `dataclasses.replace` on a scenario: `ty` does not check the steps it is given. A test that
needs its own states between phases passes every main step to the generic `Scenario`.

| Coverage plan | Observable result |
| --- | --- |
| Offline replay | RON and JSON fixtures replay seeded random binary bodies and headers, including repeated values, after the upstream stops. |
| Graceful shutdown | SIGINT and SIGTERM let active exchanges finish, flush recordings, and remove staging files. |
| Replay startup | Replay loads nested fixtures, ignores unrelated and temporary files, reports corrupt fixtures, and serves a stable snapshot after startup. |
| Recording publication | A body cut short replaces the previous fixture with the frames received. A successful replacement publishes a complete fixture atomically. |
| Streaming | The client can read the first chunk before the upstream releases the next. Replay retains the inter-chunk delay and body order. |
| Packaged proxy | The NixOS VM uses the packaged CLI against HTTP and TLS upstreams. |

CLI parsing, IR conversions, and redaction rules are covered by Rust unit tests.
The NixOS echo harness covers broad request-forwarding fidelity.
