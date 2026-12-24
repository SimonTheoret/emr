use erm_record::{RecordConfig, RecordingStopped, Redactions, StorageRecorderError, run};
use ir::{Format, STAGING_DIR};
use std::{path::Path, time::Duration};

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
async fn writer_stays_alive_until_the_callback_finishes() {
    let dir = tempfile::tempdir().unwrap();
    let staging = dir.path().join(STAGING_DIR);
    run(config(dir.path()), |state| async {
        drop(state);
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(staging.is_dir());
    })
    .await
    .unwrap();
    assert!(!staging.exists());
}

#[tokio::test]
async fn storage_failure_prevents_the_callback_from_starting() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let result = run(config(file.path()), |_| async {
        panic!("started without storage")
    })
    .await;
    assert!(matches!(
        result,
        Err(RecordingStopped::StorageInit(StorageRecorderError::CreateDirError(_, path)))
            if path == file.path()
    ));
}
