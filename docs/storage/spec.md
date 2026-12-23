# Storage specification

The structure follows [arc42](https://arc42.org). Sections 7 and 9 are omitted. Section 4 records the decisions.

## 1. Introduction and goals

### 1.1 Requirements overview

An exchange is one recorded request and its response. Its `id` is the value of the request's `x-erm-id` header. Storage saves the `id` with the exchange.

ERM runs in one of two modes. Each mode uses one storage trait:

| Mode | Trait | Operation | Behavior |
|---|---|---|---|
| Recording | `Recorder` | `save(exchange)` | Queues the exchange for the filesystem storage and returns. Replaces any earlier exchange with the same `id`. |
| Replaying | `Matcher` | `matches(id) -> Option<&Exchange>` | Returns the exchange with this `id` from the in-memory storage, or `None` if there is none. |

When replaying, ERM loads the in-memory storage from the filesystem storage at startup.

### 1.2 Quality goals

| Priority | Goal | Meaning |
|---|---|---|
| 1 | Correctness | `matches` returns exactly what `save` stored, with the same bytes, frame order, repeated headers, and delay before each body frame. `matches` never returns a request without its response. |
| 2 | Encapsulation | The rest of ERM uses only the storage traits. It never sees file names or the file format. |

## 2. Architecture constraints

- Storage is written in Rust.
- Storage runs on Linux, macOS, and Windows.
- The filesystem storage does not depend on a file format. Each Cargo feature compiles in one format, and ERM's configuration selects the format that the filesystem storage reads and writes.
- File names are valid and distinct on Linux, macOS, and Windows.
- All exchanges fit in memory.
- When recording, the directory is on a local, writable filesystem.
- All storage code lives in one Rust module. The module exposes only the `Recorder` and `Matcher` traits, one constructor for each, and the types in their signatures.

## 3. Context and scope

| Partner | Interaction with storage |
|---|---|
| Request handler, Recording mode | Proxies the request to the upstream, then calls `Recorder::save` with the complete exchange. |
| Request handler, Replaying mode | Calls `Matcher::matches` with the request's `id`. |
| ERM startup | Reads the configuration (directory, format, and mode) and calls the constructor for the selected mode. |
| Filesystem | Holds one file per exchange in the configured directory. |

## 4. Solution strategy

| Problem | Approach |
|---|---|
| A read and a write of one `id` race. | Two modes. Recording only writes, and Replaying only reads. A mode that does both would need a per-`id` lock held across the upstream call. |
| Concurrent writes to the filesystem. | One writer thread receives exchanges over a channel and writes them in order. |
| A crash leaves a partial file. | Write to a temporary file, then rename it into place. |
| `matches` must not touch the disk. | At startup, Replaying loads every exchange into an in-memory map keyed by `id`. |
| The format must be replaceable. | Cargo features compile in formats, and the configuration selects one. |
| The rest of ERM must not depend on storage internals. | One module exposes only the traits, their constructors, and the types in their signatures. |
| Bad state must not go unnoticed. | ERM exits with an error on a failed write or a corrupted file. |

## 5. Building block view

| Block | Responsibility |
|---|---|
| `Id`, `Exchange` | Public types. `Id::parse` validates an `x-erm-id` value. |
| `Recorder` trait, filesystem recorder | Sends each exchange over a channel to one writer thread, which writes the temporary file and renames it. |
| `Matcher` trait, in-memory replayer | A `HashMap<Id, Exchange>`, filled once at startup. Nothing writes to it afterward, so it needs no lock. |
| Loader | Reads the directory, parses every file, checks that each file name matches its `id`, and reports every corrupted file. |
| `Format`, private trait | Serializes and deserializes an exchange and names its extension. Each Cargo feature adds one implementation. |

## 6. Runtime view

### Startup

| Mode | Steps |
|---|---|
| Recording | Creates the directory if it is missing, replaces the staging dir `.erm-staging` inside it with an empty one, then starts the writer thread. |
| Replaying | Loads every `<id>.<ext>` file in the directory and its subdirectories into the in-memory storage. If the directory is missing or holds no exchanges, logs a warning and starts with no exchanges. |

Both modes ignore the staging dir `.erm-staging` and files with another extension. They look for files recursively. If two files hold the same `id`, Replaying keeps one of them and logs a warning that names it.

### Saving an exchange

1. Once the response body is sent or dropped, ERM calls `save`, which queues the exchange and returns. A body cut short is saved with the frames received, and ERM logs a warning.
2. The writer thread takes the next exchange, writes `.erm-staging/<id>.<ext>`, and renames it to `<id>.<ext>`.
3. If the write fails, ERM exits. See [Filesystem errors while recording](#filesystem-errors-while-recording).

### Shutdown

On Ctrl-C, or SIGTERM on Linux and macOS, ERM stops accepting connections, finishes in-flight requests, writes every queued exchange, and exits.

## 8. Cross-cutting concepts

### File names

The filesystem storage writes each exchange to `<id>.<ext>`, where `<ext>` is the selected format's extension. Saving an `id` again replaces its file.

The `Id` type accepts a value only if it:

- contains only lowercase ASCII letters, digits, `-`, and `_`,
- has 1 to 200 characters,
- is not a name that Windows reserves: `con`, `prn`, `aux`, `nul`, `com0` to `com9`, or `lpt0` to `lpt9`.

These rules give each `id` its own file name, valid on all three platforms.

Both modes check the `x-erm-id` value of each request with `Id::parse`. If the value breaks these rules, ERM answers `400 Bad Request` with a message that names the first rule it breaks. In Recording mode, ERM then forwards nothing to the upstream and saves nothing. `Id::parse` checks in this order: an empty value, a forbidden character, more than 200 characters, then a reserved name.

### Atomic writes

The filesystem storage writes each exchange to `<id>.<ext>` in the staging dir `.erm-staging` inside the directory, then renames it to `<id>.<ext>`. The staging dir is on the same filesystem as the directory, so the rename never crosses filesystems, and ERM needs no system temp dir. A crash during the write leaves the previous `<id>.<ext>` intact. The loader never reads the staging dir. Recording removes the staging dir when its writer stops, and empties a stale one at startup.

The filesystem storage does not call `fsync`. A power loss or an OS crash can still lose a recent write or leave its file empty.

### Filesystem errors while recording

If writing an exchange fails, ERM prints an error that names the file and the cause, then exits with a non-zero status. ERM never keeps proxying without recording.

### Redirects while recording

ERM follows at most `--max-redirects` redirects itself (10 by default) and records the final response under the request's `id`. At that limit, or with `--max-redirects 0`, ERM returns the `3xx` to the client. The client follows it, through ERM, so ERM records each hop.

When ERM returns a `3xx` to the client, it resolves each `Location` against the URL it called. If the target has the destination's scheme, host, and port, and its path is under the destination's path, ERM replaces `Location` with the rest of the path and the query. The client's next request then goes through ERM to the same target. ERM saves the response with the replaced `Location`, so replaying needs no destination.

If the target is outside the destination, ERM answers `502 Bad Gateway` with a message that names the `Location`, and saves nothing.

### Corrupted files while replaying

A file is corrupted if it does not parse in the selected format, if the `id` it contains breaks the rules in [File names](#file-names), or if its name does not match that `id`. At startup, ERM checks every file, prints each corrupted file with the cause, then exits with a non-zero status before it accepts connections.

## 10. Quality requirements

Every scenario passes on Linux, macOS, and Windows, with every compiled-in format.

| ID | Goal | Stimulus | Expected response |
|---|---|---|---|
| Q1 | Correctness | Save an exchange with binary body frames, repeated headers, and non-zero delays. Restart in Replaying mode and call `matches` with its `id`. | The returned exchange equals the saved one in every field. |
| Q2 | Correctness | Save the same `id` twice, then restart in Replaying mode. | One file holds the `id`, and `matches` returns the second exchange. |
| Q3 | Correctness | Leave `.erm-staging/login.<ext>` beside a valid `login.<ext>`, as an interrupted write would. Start in Replaying mode. | ERM starts, and `matches` returns the exchange in `login.<ext>`. |
| Q4 | Correctness | Truncate one file and rename another to a different valid `id`. Start in Replaying mode. | ERM lists both files with their causes and exits with a non-zero status. |
| Q5 | Correctness | Delete the directory while recording, then send a request. | ERM names the file and the cause, and exits with a non-zero status. |
| Q6 | Correctness | Send Ctrl-C while exchanges are queued. | Every queued exchange is on disk before ERM exits. |
| Q7 | Correctness | Call `Id::parse` with an uppercase letter, a `/`, `con`, an empty string, and 201 characters. | Each call returns the error that names the rule the value breaks. |
| Q8 | Encapsulation | Change the selected format in the configuration, or build with a different set of format features. | No code outside the storage module changes. |

## 11. Risks and technical debt

| Risk | Impact | Mitigation |
|---|---|---|
| All exchanges live in memory when replaying. | Large recordings can exhaust memory. | Spill exchanges to disk and keep only an index in memory. |
| The filesystem storage does not call `fsync`. | A power loss or an OS crash can lose a recent recording or leave its file empty. | The startup check reports an empty file as corrupted. Add `File::sync_all` before the rename if this matters. |
| Two ERM processes record into one directory. | They share the staging dir, so one can overwrite the other's staged file, and a process that starts clears the other's. | Run one ERM process per directory. |
| On Windows, another program has `<id>.<ext>` open while ERM replaces it. | The rename fails, and ERM exits. | The error names the file. Close the program and record again. |
| The client disconnects or the upstream fails mid-body. | The truncated exchange replaces any earlier one, and replaying serves it as a complete response. | The warning names the exchange. Record it again. |
| A client follows a redirect and sends the same `x-erm-id` value again. | The next hop replaces the `3xx` exchange, so replaying answers the first request with the last hop. | Save each hop in its own file. |

## 12. Glossary

| Term | Definition |
|---|---|
| Exchange | One recorded request and its response. |
| `id` | The value of the request's `x-erm-id` header. It identifies an exchange and names its file. |
| Recording | The mode in which ERM proxies every request to the upstream and saves each exchange. |
| Replaying | The mode in which ERM answers every request with `matches` and never contacts the upstream. |
| Upstream | The service that ERM proxies requests to. |
| Destination | The upstream URL that Recording mode is started with. ERM adds its path in front of every request path. |
| Filesystem storage | The directory of exchange files, and the code that writes and loads them. |
| In-memory storage | The map from `id` to exchange that answers `matches` when replaying. |
| Format | A serialization format that a Cargo feature compiles in and the configuration selects. |
