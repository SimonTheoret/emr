use std::path::Path;

use ahash::AHashMap;
use dir_walker::Walker;
use tracing::warn;

use super::{FixtureError, FixtureErrors, Matcher, StorageMatcherError};
use ir::{Exchange, Format, Id, MockFileName, STAGING_DIR, deserialize};

pub struct FSMatcher {
    map: AHashMap<Id, Exchange>,
}

impl FSMatcher {
    pub fn new<P: AsRef<Path>>(dir: P, format: Format) -> Result<Self, StorageMatcherError> {
        let dir = dir.as_ref();
        let format_s = format.to_string();
        let entries = if matches!(dir.try_exists(), Ok(false)) {
            None
        } else {
            let mut entries = Walker::new(dir)
                .walk_dir()
                .map_err(|err| StorageMatcherError::RecursiveDirWalking(err, dir.into()))?;
            entries.children.retain(|child| {
                child
                    .dirent
                    .as_ref()
                    .is_none_or(|dirent| dirent.file_name() != STAGING_DIR)
            });
            Some(entries)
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
    let expected_filename = MockFileName::new(exchange.give_id(), format).into_os_string();
    if path.file_name() != Some(expected_filename.as_os_str()) {
        return Err(FixtureError::ExchangeSerializationFilename {
            path: path.into(),
            expected_filename,
        });
    }
    Ok(exchange)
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
        let path = dir.path().canonicalize().unwrap().join("a.b.ron");
        std::fs::write(&path, content).unwrap();

        let Err(err) = FSMatcher::new(dir.path(), Format::Ron) else {
            panic!("a mock whose id is a.b loaded");
        };
        let StorageMatcherError::InvalidFixtures(FixtureErrors(errors)) = err else {
            panic!("unexpected matcher error: {err}");
        };
        let [FixtureError::ExchangeSerialization(cause, fixture)] = errors.as_slice() else {
            panic!("expected one deserialization error, got {errors:?}");
        };
        assert_eq!(fixture, &path);
        let reason = InvalidId::ForbiddenCharacter {
            index: 1,
            character: '.',
        };
        assert!(cause.to_string().contains(&reason.to_string()), "{cause}");
    }

    #[cfg(unix)]
    #[test]
    fn reports_every_invalid_fixture() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let nested = root.join("nested");
        std::fs::create_dir(&nested).unwrap();
        let misnamed = nested.join("wrong.ron");
        write_exchange(&misnamed, "login");
        let malformed = root.join("broken.ron");
        std::fs::write(&malformed, "(request: (").unwrap();
        let unreadable = root.join("unreadable.ron");
        write_exchange(&unreadable, "unreadable");
        std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o000)).unwrap();
        assert!(
            std::fs::read(&unreadable).is_err(),
            "file permissions are not enforced: run the tests as a non-root user"
        );

        let Err(err) = FSMatcher::new(dir.path(), Format::Ron) else {
            panic!("loaded a directory with invalid fixtures");
        };
        let message = err.to_string();
        for fixture in [&misnamed, &malformed, &unreadable] {
            assert!(
                message.contains(&fixture.display().to_string()),
                "{message}"
            );
        }
        let StorageMatcherError::InvalidFixtures(FixtureErrors(errors)) = err else {
            panic!("unexpected matcher error: {err}");
        };
        assert_eq!(errors.len(), 3, "{errors:?}");
        assert!(
            errors.iter().any(|error| matches!(
                error,
                FixtureError::ExchangeSerialization(_, path) if *path == malformed
            )),
            "{errors:?}"
        );
        assert!(
            errors.iter().any(|error| matches!(
                error,
                FixtureError::ExchangeSerializationFilename { path, expected_filename }
                    if *path == misnamed && expected_filename == "login.ron"
            )),
            "{errors:?}"
        );
        assert!(
            errors.iter().any(|error| matches!(
                error,
                FixtureError::ReadFile(cause, path)
                    if *path == unreadable && cause.kind() == std::io::ErrorKind::PermissionDenied
            )),
            "{errors:?}"
        );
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

    #[test]
    fn missing_mock_dir_loads_as_empty() {
        let dir = TempDir::new().unwrap();
        let missing = dir.path().join("mocks");

        let matcher = FSMatcher::new(&missing, Format::Ron).unwrap();

        assert!(matcher.map.is_empty());
        assert!(!missing.exists());
    }

    #[cfg(unix)]
    #[test]
    fn reports_directory_walking_error_when_parent_is_a_file() {
        let dir = TempDir::new().unwrap();
        let file = dir.path().join("file");
        std::fs::write(&file, "").unwrap();
        let mock_dir = file.join("mocks");

        let Err(err) = FSMatcher::new(&mock_dir, Format::Ron) else {
            panic!("loaded a mock directory under a regular file");
        };
        let StorageMatcherError::RecursiveDirWalking(cause, path) = err else {
            panic!("unexpected matcher error: {err}");
        };
        assert_eq!(path, mock_dir);
        assert_eq!(cause.kind(), std::io::ErrorKind::NotADirectory);
    }
}
