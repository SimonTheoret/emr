# Planned integration tests

This file lists integration tests that are planned but not written yet. Each test runs the `erm` binary on 127.0.0.1, sends it HTTP requests, and checks the responses and the mock dir.

To plan a test, add a `##` entry at the end of this file. Give it three bullets: **Setup**, **Send**, and **Expect**. When the test lands in `tests/`, delete its entry.

## Recording rejects an invalid `x-erm-id`

- **Setup.** Start an upstream that counts the requests it receives. Start `erm record` with `-D` set to that upstream and `-d` set to an empty mock dir.
- **Send.** One request with `x-erm-id: a/b`, then one request with `x-erm-id: after`.
- **Expect.** The first request gets `400 Bad Request`, and its body names the forbidden character `/` at index 1. The second request gets `200 OK`. The upstream counts one request. After `erm` exits on SIGINT, the mock dir holds only `after.ron`.

## Replaying rejects an invalid `x-erm-id`

- **Setup.** Start `erm replay` with `-d` set to an empty mock dir.
- **Send.** One request with `x-erm-id: Foo`.
- **Expect.** The request gets `400 Bad Request`, and its body names the forbidden character `F` at index 0.
