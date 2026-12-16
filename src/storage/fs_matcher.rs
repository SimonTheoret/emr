use std::{io::ErrorKind, path::Path};

use ahash::AHashMap;
use dir_walker::Walker;
use tracing::warn;

use super::{
    FixtureError, FixtureErrors, Matcher, StorageMatcherError, deserialize, exchange_file_name,
};
use crate::{
    Format,
    ir::{Exchange, Id},
};

pub struct FSMatcher {
    map: AHashMap<Id, Exchange>,
}

impl FSMatcher {
    pub fn new<P: AsRef<Path>>(dir: P, format: Format) -> Result<Self, StorageMatcherError> {
        let dir = dir.as_ref();
        let format_s = format.to_string();
        let entries = match Walker::new(dir).walk_dir() {
            Ok(entries) => Some(entries),
            Err(err)
                if err.kind() == ErrorKind::NotFound && matches!(dir.try_exists(), Ok(false)) =>
            {
                None
            }
            Err(err) => return Err(StorageMatcherError::RecursiveDirWalking(err, dir.into())),
        };
        let mut map = AHashMap::with_capacity(96);
        let mut errors = Vec::new();
        for path in entries.into_iter().flatten().filter_map(|e| {
            if e.dirent.file_type().is_ok_and(|t| t.is_file()) {
                let path = e.dirent.path();

                path.extension()
                    .is_some_and(|ext| *ext == *format_s)
                    .then_some(path)
            } else {
                None
            }
        }) {
            let ex = match read_fixture(&path, format) {
                Ok(exchange) => exchange,
                Err(err) => {
                    errors.push(err);
                    continue;
                }
            };
            let id = ex.give_id().clone();
            let duplicated = map.insert(id.clone(), ex);
            if duplicated.is_some() {
                warn!(
                    "Duplicated exchange with duplicated id '{:?}' detected at path '{:?}'",
                    id, path
                );
            }
        }
        if !errors.is_empty() {
            return Err(StorageMatcherError::InvalidFixtures(FixtureErrors(errors)));
        }
        if map.is_empty() {
            warn!(mock_dir = %dir.display(), "No exchanges found");
        }
        Ok(FSMatcher { map })
    }
}

impl Matcher for FSMatcher {
    fn matches(&self, id: Id) -> Option<&Exchange> {
        self.map.get(&id)
    }
}

fn read_fixture(path: &Path, format: Format) -> Result<Exchange, FixtureError> {
    let content = std::fs::read(path).map_err(|err| FixtureError::ReadFile(err, path.into()))?;
    let exchange = deserialize(&content, format)
        .map_err(|err| FixtureError::ExchangeSerialization(err, path.into()))?;
    let expected_filename = exchange_file_name(exchange.give_id().clone(), format);
    if path.file_name() != Some(expected_filename.as_os_str()) {
        return Err(FixtureError::ExchangeSerializationFilename {
            path: path.into(),
            expected_filename,
        });
    }
    Ok(exchange)
}
