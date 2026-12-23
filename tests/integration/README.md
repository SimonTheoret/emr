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

Use `run_scenario(setup=..., record=..., replay=..., teardown=...)` to compose a
test. Setup receives an `ExitStack` for test resources. Teardown runs before
those resources close, including when a step fails, and the resources see that
failure as a nested `with` would, but cannot suppress it. The first failure
propagates; later teardown and resource failures are attached to it as notes.

A phase (`record` or `replay`) is any callable, or a `ProcessSteps` that runs
`launch`, `post_launch`, `requests`, `post_requests`, `stop`, and `post_stop` in
order. Only `launch` is required: it creates a context manager such as
`erm(...)`, and the other steps receive its process handle. The context closes
before `post_stop`, and the process logs remain available to that hook. See
`test_record_replay.py`.

`nix build .#checks.<system>.python-lint` runs ruff and ty on every Python script.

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
