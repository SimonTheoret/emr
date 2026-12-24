use erm_record::{RecordConfig, RecordingStopped, Redactions, StorageRecorderError, run};
use ir::Format;
use std::path::Path;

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
