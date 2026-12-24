use erm_record::{RecordConfig, RecordingStopped, Redactions, StorageRecorderError, run};
use ir::Format;
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

fn config(mock_dir: &Path) -> RecordConfig {
    RecordConfig {
        mock_dir: mock_dir.to_owned(),
        format: Format::Ron,
        destination: "http://127.0.0.1/".parse().unwrap(),
        max_redirects: 0,
        redactions: Redactions::new(vec![], vec![], vec![]).unwrap(),
    }
}

#[tokio::test]
async fn storage_failure_prevents_the_callback_from_starting() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let started = AtomicBool::new(false);
    let result = run(config(file.path()), |_| async {
        started.store(true, Ordering::SeqCst);
    })
    .await;
    assert!(result.is_err());
    assert!(!started.load(Ordering::SeqCst));
}

#[tokio::test]
async fn mock_dir_that_is_a_file_reports_a_create_dir_error() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let result = run(config(file.path()), |_| async {}).await;
    assert!(matches!(
        result,
        Err(RecordingStopped::StorageInit(StorageRecorderError::CreateDirError(_, path)))
            if path == file.path()
    ));
}
