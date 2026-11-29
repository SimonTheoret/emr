use super::{Recorder, StorageRecorderError, exchange_file_name};
use crate::{Format, ir::Exchange};
use std::{
    fs::{create_dir_all, write},
    path::{Path, PathBuf},
    sync::mpsc::{Sender, channel},
    thread::{self, JoinHandle},
};
use tempfile::TempDir;
use tracing::error;

pub struct FSRecorder {
    dir: PathBuf,
    tx: Sender<Exchange>,
    writer_handle: JoinHandle<()>,
}

impl FSRecorder {
    pub fn new<P: AsRef<Path>>(dir: P, format: Format) -> Result<Self, StorageRecorderError> {
        create_dir_all(&dir)
            .map_err(|e| StorageRecorderError::CreateDirError(e, PathBuf::from(dir.as_ref())))?;
        let (tx, rx) = channel::<Exchange>();

        let tmp_dir = TempDir::new().map_err(|e| StorageRecorderError::CreateTmpDirError(e))?;
        let dir_owned = dir.as_ref().to_path_buf();
        let f = move |ex: Exchange| -> Result<(), StorageRecorderError> {
            let id = ex.give_id().clone();
            let content = crate::storage::serialize(ex, format)?;
            let fname = exchange_file_name(id, format);
            let tmp_path = tmp_dir.path().join(&fname);
            write(&tmp_path, &content)
                .map_err(|err| StorageRecorderError::WriteIssue(err, tmp_path.clone()))?;
            let dest = (&dir_owned).join(&fname);
            std::fs::rename(&tmp_path, &dest)
                .map_err(|err| StorageRecorderError::RenameError(err, tmp_path, dest))?;
            Ok(())
        };

        let handle = thread::spawn(move || {
            for ex in rx.iter() {
                let id = ex.give_id().clone();
                let res = f(ex);
                match res {
                    Result::Ok(_) => {}
                    Result::Err(e) => {
                        error!("Error with exchange {:#?}: {}", id, e);
                        panic!("Error when writing exchange: {e}")
                    }
                }
            }
        });
        Ok(Self {
            dir: dir.as_ref().to_owned(),
            tx,
            writer_handle: handle,
        })
    }
    pub fn close(self) {
        self.writer_handle.join();
    }
}
impl Recorder for FSRecorder {
    fn save(&self, exchange: Exchange) -> Result<(), StorageRecorderError> {
        self.tx
            .send(exchange)
            .map_err(|err| StorageRecorderError::WriterClosed(Box::new(err)))
    }
}
