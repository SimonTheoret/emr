use std::{
    fs,
    net::SocketAddr,
    path::Path,
    process::{ExitStatus, Stdio},
    thread,
    time::Duration,
};

use rustix::process::{Pid, Signal, kill_process};
use tempfile::NamedTempFile;
use tokio::{
    process::{Child, Command},
    time::timeout,
};

use super::{
    http::{LOOPBACK, is_healthy},
    wait::{TIMEOUT, wait_for, wait_until},
};

pub type Port = u16;

/// Lets the OS pick the port, which ERM then logs: reserving one up front races other tests.
const ANY_FREE_PORT: &str = "0";
const LISTENING_ON: &str = "Listening on ";

/// The `erm` subcommand a process runs.
#[derive(Debug, Clone, Copy)]
pub enum Mode {
    Record,
    Replay,
}

/// A running `erm` process, its output captured in a log.
/// Dropping it while it runs kills it and panics: stop it to check how it exits.
pub struct Erm {
    pub port: Port,
    child: Child,
    log: NamedTempFile,
}

impl Mode {
    fn give_subcommand(self) -> &'static str {
        match self {
            Mode::Record => "record",
            Mode::Replay => "replay",
        }
    }
}

impl Erm {
    /// Starts `erm <mode>` on `mock_dir` with extra CLI `args`, then waits until it answers.
    pub async fn launch(mode: Mode, mock_dir: &Path, args: &[&str]) -> Erm {
        let log = tempfile::Builder::new()
            .prefix("erm-log-")
            .tempfile()
            .expect("create the ERM log");
        // One open file shared by stdout and stderr, so their lines interleave.
        let output = log.as_file().try_clone().expect("open the ERM log");
        let mut child = Command::new(env!("CARGO_BIN_EXE_erm"))
            .arg(mode.give_subcommand())
            .arg("--mock-dir")
            .arg(mock_dir)
            .args(["--port", ANY_FREE_PORT])
            .args(args)
            .env("NO_PROXY", LOOPBACK)
            .env("no_proxy", LOOPBACK)
            // The port comes from the `Listening on` line: keep it logged and free of colour codes.
            .env("RUST_LOG", "info")
            .env("NO_COLOR", "1")
            .stdin(Stdio::null())
            .stdout(output.try_clone().expect("open the ERM log"))
            .stderr(output)
            .kill_on_drop(true)
            .spawn()
            .expect("spawn erm");
        let find_port = async || find_listening_port(&mut child, log.path());
        let port = wait_for(find_port)
            .await
            .unwrap_or_else(|| panic!("ERM never logged its port\n{}", read_log(log.path())));
        let mut erm = Erm { port, child, log };
        let what = format!("ERM answers on port {port}");
        wait_until(&what, async || erm.is_ready().await).await;
        erm
    }

    /// What the process has printed so far.
    pub fn logs(&self) -> String {
        read_log(self.log.path())
    }

    /// Sends `signal` to the process, unless it exited and was reaped.
    pub fn signal(&self, signal: Signal) {
        let Some(id) = self.child.id() else { return };
        let pid = i32::try_from(id).ok().and_then(Pid::from_raw);
        let pid = pid.unwrap_or_else(|| panic!("{id} is not a process id"));
        kill_process(pid, signal).unwrap_or_else(|error| panic!("signalling ERM failed: {error}"));
    }

    /// Waits up to `limit` for the process to exit.
    pub async fn wait_for_exit(&mut self, limit: Duration) -> ExitStatus {
        let exited = timeout(limit, self.child.wait()).await;
        let exited = exited.unwrap_or_else(|_| panic!("ERM did not exit within {limit:?}"));
        exited.expect("wait for ERM")
    }

    /// Sends `signal`, then requires a zero exit status within `TIMEOUT`.
    pub async fn stop(mut self, signal: Signal) {
        self.signal(signal);
        let status = self.wait_for_exit(TIMEOUT).await;
        assert!(status.success(), "ERM exited with {status} on {signal:?}");
    }

    async fn is_ready(&mut self) -> bool {
        if let Some(status) = self.child.try_wait().expect("poll ERM") {
            panic!("ERM exited with {status} before answering");
        }
        is_healthy(self.port).await
    }
}

impl Drop for Erm {
    fn drop(&mut self) {
        let is_running = matches!(self.child.try_wait(), Ok(None));
        if is_running {
            // Best effort: kill_on_drop retries when the child is dropped.
            let _ = self.child.start_kill();
        }
        if thread::panicking() {
            eprintln!("ERM log:\n{}", self.logs());
        } else if is_running {
            panic!("ERM still ran when dropped: stop it to check its exit status");
        }
    }
}

/// The port that ERM logged it listens on, once it has; panics if ERM exited.
fn find_listening_port(child: &mut Child, log: &Path) -> Option<Port> {
    let logs = read_log(log);
    if let Some(status) = child.try_wait().expect("poll ERM") {
        panic!("ERM exited with {status} before listening\n{logs}");
    }
    let (_, rest) = logs.split_once(LISTENING_ON)?;
    // Without its newline, the line may still be partly written.
    let (address, _) = rest.split_once('\n')?;
    let address: SocketAddr = address
        .trim()
        .parse()
        .unwrap_or_else(|error| panic!("ERM logged a bad address {address:?}: {error}"));
    Some(address.port())
}

fn read_log(log: &Path) -> String {
    match fs::read(log) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(error) => format!("<the ERM log is unreadable: {error}>"),
    }
}
