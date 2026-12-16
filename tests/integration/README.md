# Integration tests

Run the process suite on Linux from the repository root.

```sh
cargo build --locked --all-features
ERM_BINARY=target/debug/erm python3 -m unittest discover -v -s tests/integration
```

The suite uses the real ERM executable, loopback HTTP, and private temporary directories.

| Coverage plan | Observable result |
| --- | --- |
| Offline replay | RON and JSON fixtures serve the original binary response and repeated headers after the upstream stops. |
| Graceful shutdown | SIGINT and SIGTERM let active exchanges finish, flush recordings, and remove staging files. |
| Replay startup | Replay loads nested fixtures, ignores unrelated and temporary files, reports corrupt fixtures, and serves a stable snapshot after startup. |
| Recording publication | A failed upstream body preserves the previous fixture. A successful replacement publishes a complete fixture atomically. |
| Streaming | The client receives headers and body chunks as the upstream releases them. Replay retains the header-to-body and inter-chunk delays and body order. |
| Packaged proxy | The NixOS VM uses the packaged CLI against HTTP and TLS upstreams. |

CLI parsing, IR conversions, and redaction rules are covered by Rust unit tests.
The NixOS echo harness covers broad request-forwarding fidelity.
