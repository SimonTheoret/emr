use super::{Recorder, Redactions, STAGING_DIR, StorageRecorderError, exchange_file_name};
use crate::{Format, ir::Exchange};
use std::{
    fs::{create_dir_all, remove_dir_all, write},
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::mpsc::{Sender, channel},
    thread::{self, JoinHandle},
};
use tempfile::Builder;
use tracing::{Span, error, info};

pub struct FSRecorder {
    tx: Sender<(Exchange, Span)>,
    _writer_handle: JoinHandle<()>,
}

impl FSRecorder {
    pub fn new<P: AsRef<Path>>(
        dir: P,
        format: Format,
        redactions: Redactions,
    ) -> Result<Self, StorageRecorderError> {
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
            let id = ex.give_id().clone();
            let content = crate::storage::serialize(ex, format)?;
            let fname = exchange_file_name(id, format);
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
            for (ex, span) in rx.iter() {
                let _guard = span.enter();
                let res = f(&owned_dir, ex);
                match res {
                    Result::Ok(_) => info!("Written exchange to disk"),
                    Result::Err(e) => {
                        error!("Error with exchange: {e}");
                        panic!("Error when writing exchange: {e}")
                    }
                }
            }
        });
        Ok(Self {
            tx,
            _writer_handle: handle,
        })
    }
    pub fn close(self) {
        info!("Waiting on writer.");
        let Self { tx, _writer_handle } = self;
        drop(tx);
        _writer_handle
            .join()
            .expect("error when joining writer thread");
        info!("Writer is done.");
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
    use std::process::Command;
    use tempfile::TempDir;

    const CHILD_MOCK_DIR: &str = "ERM_TEST_CHILD_MOCK_DIR";

    #[test]
    fn records_into_mock_dir_when_tmpdir_is_missing() {
        if let Some(mock_dir) = std::env::var_os(CHILD_MOCK_DIR) {
            let recorder = FSRecorder::new(
                &mock_dir,
                Format::Ron,
                Redactions::new(vec![], vec![], vec![]).unwrap(),
            )
            .unwrap();
            let exchange =
                Exchange::with_headers("abc", HeaderMap::new().into(), HeaderMap::new().into());
            recorder.save(exchange).unwrap();
            recorder.close();
            return;
        }

        let root = TempDir::new().unwrap();
        let mock_dir = root.path().join("mocks");
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "storage::fs_recorder::tests::records_into_mock_dir_when_tmpdir_is_missing",
            ])
            .env("TMPDIR", root.path().join("missing"))
            .env(CHILD_MOCK_DIR, &mock_dir)
            .output()
            .unwrap();
        assert!(
            child.status.success(),
            "{}",
            String::from_utf8_lossy(&child.stdout)
        );

        let written = std::fs::read(mock_dir.join("abc.ron")).unwrap();
        let exchange = crate::storage::deserialize(&written, Format::Ron).unwrap();
        assert_eq!(exchange.give_id().as_str(), "abc");
    }

    #[test]
    fn startup_discards_staged_leftovers_and_close_leaves_only_mocks() {
        let dir = TempDir::new().unwrap();
        let leftover = dir.path().join(STAGING_DIR);
        std::fs::create_dir(&leftover).unwrap();
        std::fs::write(leftover.join("old.ron"), "(partial").unwrap();
        let recorder = FSRecorder::new(
            dir.path(),
            Format::Ron,
            Redactions::new(vec![], vec![], vec![]).unwrap(),
        )
        .unwrap();
        let exchange =
            Exchange::with_headers("abc", HeaderMap::new().into(), HeaderMap::new().into());

        recorder.save(exchange).unwrap();
        recorder.close();

        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, ["abc.ron"]);
    }

    #[test]
    fn written_exchange_omits_ignored_headers() {
        let dir = TempDir::new().unwrap();
        let recorder = FSRecorder::new(
            dir.path(),
            Format::Ron,
            Redactions::new(vec!["authorization".parse().unwrap()], vec![], vec![]).unwrap(),
        )
        .unwrap();
        let mut request = HeaderMap::new();
        request.append("authorization", HeaderValue::from_static("Bearer secret"));
        request.append("accept", HeaderValue::from_static("*/*"));
        let exchange =
            Exchange::with_headers("abc", request.into(), HeadersIR::from(HeaderMap::new()));
        let id = exchange.give_id().clone();

        recorder.save(exchange).unwrap();
        recorder.close();

        let written = std::fs::read(dir.path().join(exchange_file_name(id, Format::Ron))).unwrap();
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
        let recorder = FSRecorder::new(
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
        recorder.close();

        let written = std::fs::read(dir.path().join(exchange_file_name(id, Format::Ron))).unwrap();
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
