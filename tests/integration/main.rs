//! Runs the `erm` binary on loopback against test upstreams.
// The tests stop ERM with Unix signals.
#![cfg(unix)]

mod graceful_shutdown;
mod harness;
mod record_replay;
