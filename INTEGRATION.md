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

## Recording returns an upstream redirect to the client with `--max-redirects 0`

- **Setup.** Start an upstream that answers `/redir` with `302 Found`, `Location: /target` and the body `redirect body`, answers `/target` with `200 OK`, and logs each request with its method, body and `Referer`. Start `erm record` with `-D` set to that upstream and `--max-redirects 0`.
- **Send.** A `GET /redir` with `x-erm-id: get-redir`, then a `POST /redir` with the body `hello` and `x-erm-id: post-redir`.
- **Expect.** Both requests get the `302 Found` with `Location: /target` and the body `redirect body`. The upstream logs only the two requests to `/redir`, and the `POST` keeps its body. After `erm` exits on SIGINT, both mocks store status `302` and a response URL ending in `/redir`.

## Recording follows redirects up to `--max-redirects`

- **Setup.** Start an upstream that answers `/a` with a `302` to `/b`, `/b` with a `302` to `/c`, and `/c` with `200 OK`, and logs each request with its `Referer`. Start `erm record` with `--max-redirects 1`.
- **Send.** A `GET /a` with `x-erm-id: hops`.
- **Expect.** The request gets the `302 Found` from `/b` with `Location: /c`. The upstream logs `/a` and `/b`, never `/c`, and no request carries a `Referer`. The mock stores status `302` and a response URL ending in `/b`.
