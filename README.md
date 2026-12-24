# erm

`erm` is a record/replay HTTP proxy for building reliable mocks around complex, slow, or unreliable upstream services.

The project aims to be simple to operate, easy to inspect, correct in how it captures HTTP traffic, and performant enough to sit in front of real development and test workloads.


## Why

Mocking HTTP services is often easy for simple JSON APIs and painful for everything else: streaming responses, flaky services, expensive calls, unusual headers, large bodies, and timing-sensitive behavior.

`erm` is intended to make those cases practical by recording real traffic once and replaying it later from editable, inspectable files.

## Logging

Set log levels with `RUST_LOG`, in [`EnvFilter` syntax](https://docs.rs/tracing-subscriber/latest/tracing_subscriber/filter/struct.EnvFilter.html). Each crate logs under its own target, and its modules under `<target>::<module>` (e.g. `erm_record::storage::fs_recorder`):

| Target | Crate |
| --- | --- |
| `erm` | the proxy binary |
| `erm_ir` | HTTP representations and recording formats |
| `erm_record` | forwarding and recording |
| `erm_replay` | replaying recordings |

The four share one level: `erm=<level>` if set, else `--debug`, else a bare level such as `RUST_LOG=warn`, else info. A directive naming one of them changes only that crate, e.g. `RUST_LOG=erm_record=debug`.
