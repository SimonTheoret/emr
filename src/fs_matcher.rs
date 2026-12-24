use std::path::Path;

use ahash::AHashMap;
use dir_walker::Walker;
use tracing::warn;

use ir::DeserializationError;
use ir::{Exchange, Format, Id, MockFileName, STAGING_DIR, deserialize};
use std::{ffi::OsString, io, path::PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum StorageMatcherError {
    #[error("could not deserialize the exchange at {1}. Underlying issue: {0}")]
    ExchangeSerialization(DeserializationError, PathBuf),
    #[error(
        "file at {:?} does not have the expected filename: {:?}",
        path,
        expected_filename
    )]
    ExchangeSerializationFilename {
        path: PathBuf,
        expected_filename: OsString,
    },
    #[error("error reading '{1}. Underlying issue: {0}")]
    ReadFile(io::Error, PathBuf),
    #[error("could not walk directory '{1}. Underlying issue: {0}")]
    RecursiveDirWalking(io::Error, PathBuf),
}

pub trait Matcher: Sized {
    fn matches(&self, id: Id) -> Option<&Exchange>;
}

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
            let expected_filename = MockFileName::new(ex.give_id(), format).into_os_string();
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
    use http::HeaderMap;
    use ir::{InvalidId, serialize};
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
        std::fs::write(path, serialize(exchange, Format::Ron).unwrap()).unwrap();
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
    fn loader_reads_mocks_in_subdirectories() {
        let dir = TempDir::new().unwrap();
        let deeper = dir.path().join("nested").join("deeper");
        std::fs::create_dir_all(&deeper).unwrap();
        let signup = write_exchange(&dir.path().join("signup.ron"), "signup");
        let login = write_exchange(&dir.path().join("nested").join("login.ron"), "login");
        let logout = write_exchange(&deeper.join("logout.ron"), "logout");

        let matcher = FSMatcher::new(dir.path(), Format::Ron).unwrap();

        assert!(matcher.matches(signup).is_some());
        assert!(matcher.matches(login).is_some());
        assert!(matcher.matches(logout).is_some());
    }

    #[test]
    fn interrupted_write_in_the_staging_dir_leaves_the_mock_in_place() {
        let dir = TempDir::new().unwrap();
        let login = write_exchange(&dir.path().join("login.ron"), "login");
        let complete = std::fs::read(dir.path().join("login.ron")).unwrap();
        let staging = dir.path().join(STAGING_DIR);
        std::fs::create_dir(&staging).unwrap();
        std::fs::write(staging.join("login.ron"), &complete[..complete.len() / 2]).unwrap();

        let matcher = FSMatcher::new(dir.path(), Format::Ron).unwrap();

        let expected =
            Exchange::with_headers("login", HeaderMap::new().into(), HeaderMap::new().into());
        assert_eq!(matcher.matches(login), Some(&expected));
    }
}
