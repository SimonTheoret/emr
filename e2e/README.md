# End-to-end tests

Run the CI process check against the Nix package on x86-64 Linux. Use
`aarch64-linux` in the output path on ARM Linux.

```sh
nix build --no-link --print-build-logs .#checks.x86_64-linux.process-e2e
```

These commands run the suite against a local debug build. `nix develop` provides Python 3.15.

```sh
cargo build --locked --all-features
ERM_BINARY=target/debug/erm python3 -m unittest discover -v -s e2e
```

The suite uses the real ERM executable, loopback HTTP, and private temporary directories.

`nix build .#checks.<system>.python-lint` runs ruff and ty on every Python script.

| Coverage plan | Observable result |
| --- | --- |
| Offline replay | RON and JSON fixtures replay seeded random binary bodies and headers, including repeated values, after the upstream stops. |
| Graceful shutdown | SIGINT and SIGTERM let active exchanges finish, flush recordings, and remove staging files. |
| Replay startup | Replay loads nested fixtures, ignores unrelated and temporary files, reports corrupt fixtures, and serves a stable snapshot after startup. |
| Recording publication | A body cut short replaces the previous fixture with the frames received. A successful replacement publishes a complete fixture atomically. |
| Streaming | The client can read the first chunk before the upstream releases the next. Replay retains the inter-chunk delay and body order. |
| Log levels | The workspace crates share one level; `RUST_LOG` directives for one crate or a dependency change only that target. |
| Packaged proxy | The NixOS VM uses the packaged CLI against HTTP and TLS upstreams. |

CLI parsing, IR conversions, and redaction rules are covered by Rust unit tests. The Rust
integration suite in `tests/integration` (`cargo test`) also covers offline replay and graceful
shutdown.
The NixOS echo harness covers broad request-forwarding fidelity.
