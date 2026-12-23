use super::{MockFileName, Recorder, Redactions, STAGING_DIR, StorageRecorderError};
use crate::{Format, ir::Exchange};
use std::{
    any::Any,
    fs::{create_dir_all, remove_dir_all, write},
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::mpsc::{Sender, channel},
    thread::{self, JoinHandle},
};
use tempfile::Builder;
use thiserror::Error;
use tokio::sync::oneshot;
use tracing::{Span, error, info};

/// Queues exchanges for the writer thread.
pub struct FSRecorder {
    tx: Sender<(Exchange, Span)>,
}

/// The thread writing queued exchanges to the mock dir.
/// It stops at the first failed write, or once the `FSRecorder` is dropped and its queue is written.
pub struct FSWriter(JoinHandle<()>);

/// The writer thread panicked; holds the panic message.
#[derive(Debug, Error)]
#[error("the writer thread panicked: {0}")]
pub struct WriterPanicked(String);

impl WriterPanicked {
    fn new(payload: Box<dyn Any + Send>) -> Self {
        let message = payload
            .downcast_ref::<&str>()
            .map(|message| message.to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "non-string panic payload".to_string());
        Self(message)
    }
}

impl FSWriter {
    /// Blocks until the writer thread stops.
    pub fn wait(self) -> Result<(), WriterPanicked> {
        info!("Waiting on writer.");
        self.0.join().map_err(WriterPanicked::new)?;
        info!("Writer is done.");
        Ok(())
    }
}

impl FSRecorder {
    pub fn new<P: AsRef<Path>>(
        dir: P,
        format: Format,
        redactions: Redactions,
        stopped: oneshot::Sender<StorageRecorderError>,
    ) -> Result<(Self, FSWriter), StorageRecorderError> {
        let owned_dir = dir.as_ref().to_owned();
        create_dir_all(&dir)
            .map_err(|e| StorageRecorderError::CreateDirError(e, PathBuf::from(dir.as_ref())))?;
        let (tx, rx) = channel::<(Exchange, Span)>();

        let staging_path = owned_dir.join(STAGING_DIR);
        if let Err(err) = remove_dir_all(&staging_path)
            && err.kind() != ErrorKind::NotFound
        {
            return Err(StorageRecorderError::StagingDirError(err, staging_path));
        }
        let staging_dir = Builder::new()
            .prefix(STAGING_DIR)
            .rand_bytes(0)
            .tempdir_in(&owned_dir)
            .map_err(|err| StorageRecorderError::StagingDirError(err, staging_path))?;
        let f = move |dir_ref: &Path, mut ex: Exchange| -> Result<(), StorageRecorderError> {
            redactions.apply(&mut ex);
            let fname = MockFileName::new(ex.give_id(), format);
            let content = crate::storage::serialize(ex, format)?;
            let tmp_path = staging_dir.path().join(&fname);
            write(&tmp_path, &content)
                .map_err(|err| StorageRecorderError::WriteIssue(err, tmp_path.clone()))?;
            let dest = dir_ref.join(&fname);
            std::fs::rename(&tmp_path, &dest)
                .map_err(|err| StorageRecorderError::RenameError(err, tmp_path, dest))?;
            Ok(())
        };

        let handle = thread::spawn(move || {
            // Each exchange carries the span of the request that produced it,
            // so the write is logged under that request's id.
            let failure = rx.into_iter().find_map(|(ex, span)| {
                let _guard = span.enter();
                match f(&owned_dir, ex) {
                    Ok(()) => {
                        info!("Written exchange to disk");
                        None
                    }
                    Err(e) => {
                        error!("Error with exchange: {e}");
                        Some(e)
                    }
                }
            });
            if let Some(failure) = failure {
                let _ = stopped.send(failure);
            }
        });
        Ok((Self { tx }, FSWriter(handle)))
    }
}

impl Recorder for FSRecorder {
    fn save(&self, exchange: Exchange) -> Result<(), StorageRecorderError> {
        self.tx
            .send((exchange, Span::current()))
            .map_err(|err| StorageRecorderError::WriterClosed(Box::new(err)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ir::HeadersIR, storage::QueryRule};
    use http::{HeaderMap, HeaderValue};
    use tempfile::TempDir;

    fn exchange(id: &str) -> Exchange {
        Exchange::with_headers(id, HeaderMap::new().into(), HeaderMap::new().into())
    }

    fn recorder_on_a_lost_mock_dir(
        dir: &Path,
    ) -> (
        FSRecorder,
        FSWriter,
        oneshot::Receiver<StorageRecorderError>,
    ) {
        let redactions = Redactions::new(vec![], vec![], vec![]).unwrap();
        let (stopped_tx, stopped) = oneshot::channel();
        let (recorder, writer) = FSRecorder::new(dir, Format::Ron, redactions, stopped_tx).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        std::fs::write(dir, "").unwrap();
        (recorder, writer, stopped)
    }

    #[test]
    fn failed_write_is_reported_and_stops_the_writer_without_panicking() {
        let parent = TempDir::new().unwrap();
        let dir = parent.path().join("mocks");
        let (recorder, writer, stopped) = recorder_on_a_lost_mock_dir(&dir);

        recorder.save(exchange("lost")).unwrap();

        let failure = stopped
            .blocking_recv()
            .expect("the writer stopped without reporting");
        assert!(
            failure.to_string().contains(dir.to_str().unwrap()),
            "{failure}"
        );
        drop(recorder);
        writer.wait().unwrap();
    }

    #[test]
    fn wait_returns_the_panic_of_the_writer_thread() {
        let cases: [(fn(), &str); 3] = [
            (|| panic!("static message"), "static message"),
            (
                || std::panic::panic_any(String::from("owned message")),
                "owned message",
            ),
            (|| std::panic::panic_any(7), "non-string panic payload"),
        ];
        for (panic, message) in cases {
            let failure = FSWriter(thread::spawn(panic)).wait().unwrap_err();

            assert_eq!(
                failure.to_string(),
                format!("the writer thread panicked: {message}")
            );
        }
    }

    #[test]
    fn save_after_the_writer_stopped_returns_an_error() {
        let parent = TempDir::new().unwrap();
        let (recorder, _writer, stopped) =
            recorder_on_a_lost_mock_dir(&parent.path().join("mocks"));
        recorder.save(exchange("lost")).unwrap();
        stopped.blocking_recv().unwrap();

        let refused = recorder.save(exchange("refused"));

        assert!(
            matches!(refused, Err(StorageRecorderError::WriterClosed(_))),
            "{refused:?}"
        );
    }

    #[test]
    fn startup_discards_staged_leftovers_and_the_writer_leaves_only_mocks() {
        let dir = TempDir::new().unwrap();
        let leftover = dir.path().join(STAGING_DIR);
        std::fs::create_dir(&leftover).unwrap();
        std::fs::write(leftover.join("old.ron"), "(partial").unwrap();
        let (recorder, writer) = FSRecorder::new(
            dir.path(),
            Format::Ron,
            Redactions::new(vec![], vec![], vec![]).unwrap(),
            oneshot::channel().0,
        )
        .unwrap();
        let exchange =
            Exchange::with_headers("abc", HeaderMap::new().into(), HeaderMap::new().into());

        recorder.save(exchange).unwrap();
        drop(recorder);
        writer.wait().unwrap();

        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, ["abc.ron"]);
    }

    #[test]
    fn written_exchange_omits_ignored_headers() {
        let dir = TempDir::new().unwrap();
        let (recorder, writer) = FSRecorder::new(
            dir.path(),
            Format::Ron,
            Redactions::new(vec!["authorization".parse().unwrap()], vec![], vec![]).unwrap(),
            oneshot::channel().0,
        )
        .unwrap();
        let mut request = HeaderMap::new();
        request.append("authorization", HeaderValue::from_static("Bearer secret"));
        request.append("accept", HeaderValue::from_static("*/*"));
        let exchange =
            Exchange::with_headers("abc", request.into(), HeadersIR::from(HeaderMap::new()));
        let id = exchange.give_id().clone();

        recorder.save(exchange).unwrap();
        drop(recorder);
        writer.wait().unwrap();

        let written = std::fs::read(dir.path().join(MockFileName::new(&id, Format::Ron))).unwrap();
        let headers = crate::storage::deserialize(&written, Format::Ron)
            .unwrap()
            .request
            .parts
            .headers;
        assert!(!headers.0.contains_key(&"authorization".parse().unwrap()));
        assert!(headers.0.contains_key(&"accept".parse().unwrap()));
        assert!(!String::from_utf8_lossy(&written).contains("secret"));
    }

    #[test]
    fn written_exchange_omits_redacted_query_params() {
        let dir = TempDir::new().unwrap();
        let (recorder, writer) = FSRecorder::new(
            dir.path(),
            Format::Ron,
            Redactions::new(
                vec![],
                vec![],
                vec![
                    QueryRule::ignore_name("api_key").unwrap(),
                    QueryRule::replace_name("token=REDACTED").unwrap(),
                ],
            )
            .unwrap(),
            oneshot::channel().0,
        )
        .unwrap();
        let mut exchange =
            Exchange::with_headers("abc", HeaderMap::new().into(), HeaderMap::new().into());
        exchange.request.parts.uri = "/path?api_key=secret1&token=secret2&q=1".parse().unwrap();
        exchange.response.parts.url = "http://upstream.test/path?api_key=secret1&token=secret2&q=1"
            .parse()
            .unwrap();
        let id = exchange.give_id().clone();

        recorder.save(exchange).unwrap();
        drop(recorder);
        writer.wait().unwrap();

        let written = std::fs::read(dir.path().join(MockFileName::new(&id, Format::Ron))).unwrap();
        let exchange = crate::storage::deserialize(&written, Format::Ron).unwrap();
        assert_eq!(
            exchange.request.parts.uri.to_string(),
            "/path?token=REDACTED&q=1"
        );
        assert_eq!(
            exchange.response.parts.url.as_str(),
            "http://upstream.test/path?token=REDACTED&q=1"
        );
        assert!(!String::from_utf8_lossy(&written).contains("secret"));
    }
}
