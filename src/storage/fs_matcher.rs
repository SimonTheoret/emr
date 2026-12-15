use std::path::Path;

use ahash::AHashMap;
use dir_walker::Walker;
use tracing::warn;

use super::{Matcher, STAGING_DIR, StorageMatcherError, deserialize, exchange_file_name};
use crate::{
    Format,
    ir::{Exchange, Id},
};

pub struct FSMatcher {
    map: AHashMap<Id, Exchange>,
}

impl FSMatcher {
    pub fn new<P: AsRef<Path>>(dir: P, format: Format) -> Result<Self, StorageMatcherError> {
        let mut walker = Walker::new(&dir);
        let format_s = format.to_string();
        let mut entries = walker.walk_dir().map_err(|err| {
            StorageMatcherError::RecursiveDirWalking(err, dir.as_ref().to_path_buf())
        })?;
        entries.children.retain(|child| {
            child
                .dirent
                .as_ref()
                .is_none_or(|dirent| dirent.file_name() != STAGING_DIR)
        });
        let mut map = AHashMap::with_capacity(96);
        for p in entries.into_iter().filter_map(|e| {
            if e.dirent.file_type().is_ok_and(|t| t.is_file()) {
                let path = e.dirent.path();

                path.extension()
                    .is_some_and(|ext| *ext == *format_s)
                    .then_some(path)
            } else {
                None
            }
        }) {
            let content_r = std::fs::read(&p);
            let content = match content_r {
                Ok(c) => c,
                Err(err) => return Err(StorageMatcherError::ReadFile(err, p)),
            };
            let ex_r = deserialize(&content, format);
            let ex = match ex_r {
                Ok(e) => e,
                Err(err) => return Err(StorageMatcherError::ExchangeSerialization(err, p)),
            };
            let ex_id = ex.give_id().clone();
            let expected_filename = exchange_file_name(ex_id, format);
            if p.file_name().expect("Should have a filename") != expected_filename {
                return Err(StorageMatcherError::ExchangeSerializationFilename {
                    path: p,
                    expected_filename,
                });
            }
            let id = ex.give_id().clone();
            let duplicated = map.insert(id.clone(), ex);
            if duplicated.is_some() {
                warn!(
                    "Duplicated exchange with duplicated id '{:?}' detected at path '{:?}'",
                    id,
                    p.clone()
                );
            }
        }
        Ok(FSMatcher { map })
    }
}

impl Matcher for FSMatcher {
    fn matches(&self, id: Id) -> Option<&Exchange> {
        self.map.get(&id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ir::InvalidId, storage::serialize};
    use http::HeaderMap;
    use tempfile::TempDir;

    #[test]
    fn mock_whose_id_breaks_the_rule_fails_to_load() {
        let dir = TempDir::new().unwrap();
        let exchange = Exchange::with_headers(
            "placeholder",
            HeaderMap::new().into(),
            HeaderMap::new().into(),
        );
        let content = serialize(exchange, Format::Ron)
            .unwrap()
            .replace(r#"Text("placeholder")"#, r#"Text("a.b")"#);
        let path = dir.path().join("a.b.ron");
        std::fs::write(&path, content).unwrap();

        let Err(err) = FSMatcher::new(dir.path(), Format::Ron) else {
            panic!("a mock whose id is a.b loaded");
        };
        assert!(
            matches!(&err, StorageMatcherError::ExchangeSerialization(_, p) if *p == path),
            "{err}"
        );
        let reason = InvalidId::ForbiddenCharacter {
            index: 1,
            character: '.',
        };
        assert!(err.to_string().contains(&reason.to_string()), "{err}");
    }

    fn write_exchange(path: &Path, id: &str) -> Id {
        let exchange = Exchange::with_headers(id, HeaderMap::new().into(), HeaderMap::new().into());
        let id = exchange.give_id().clone();
        std::fs::write(
            path,
            crate::storage::serialize(exchange, Format::Ron).unwrap(),
        )
        .unwrap();
        id
    }

    #[test]
    fn loader_skips_files_left_in_the_staging_dir() {
        let dir = TempDir::new().unwrap();
        let login = write_exchange(&dir.path().join("login.ron"), "login");
        let staging = dir.path().join(STAGING_DIR);
        std::fs::create_dir(&staging).unwrap();
        let staged = write_exchange(&staging.join("staged.ron"), "staged");
        std::fs::write(staging.join("partial.ron"), "(request: (").unwrap();

        let matcher = FSMatcher::new(dir.path(), Format::Ron).unwrap();

        assert!(matcher.matches(login).is_some());
        assert!(matcher.matches(staged).is_none());
    }

    #[test]
    fn loader_ignores_mock_files_in_subdirectories() {
        let dir = TempDir::new().unwrap();
        let nested = dir.path().join("nested");
        std::fs::create_dir(&nested).unwrap();
        let write = |path: &Path, id: &str| {
            let exchange =
                Exchange::with_headers(id, HeaderMap::new().into(), HeaderMap::new().into());
            std::fs::write(path, serialize(exchange, Format::Ron).unwrap()).unwrap();
            Id::parse(id.as_bytes()).unwrap()
        };
        let signup = write(&dir.path().join("signup.ron"), "signup");
        let login = write(&nested.join("login.ron"), "login");

        let matcher = FSMatcher::new(dir.path(), Format::Ron).unwrap();

        assert!(matcher.matches(signup).is_some());
        assert!(matcher.matches(login).is_none());
    }
}
