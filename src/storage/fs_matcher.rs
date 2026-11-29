use std::path::Path;

use ahash::AHashMap;
use dir_walker::Walker;
use tracing::warn;

use super::{Matcher, StorageMatcherError, deserialize};
use crate::{
    Format,
    ir::{Exchange, Id},
    storage::StorageMatcherError::{ExchangeSerializationError, ReadFileError},
};

pub struct FSMatcher {
    map: AHashMap<Id, Exchange>,
}

impl Matcher for FSMatcher {
    fn new<P: AsRef<Path>>(dir: P, format: Format) -> Result<Self, StorageMatcherError> {
        let mut walker = Walker::new(&dir).skip_dotted();
        let format_s = format.to_string();
        let entries = walker.walk_dir().map_err(|err| {
            StorageMatcherError::RecursiveDirWalkingError(err, dir.as_ref().to_path_buf())
        })?;
        let mut map = AHashMap::with_capacity(96);
        for p in entries.into_iter().filter_map(|e| {
            let path = e.dirent.path();
            path.extension()
                .is_some_and(|ext| *ext == *format_s)
                .then_some(path)
        }) {
            let content_r = std::fs::read(&p);
            let content = match content_r {
                Ok(c) => c,
                Err(err) => return Err(ReadFileError(err, p)),
            };
            let ex_r = deserialize(&content, format);
            let ex = match ex_r {
                Ok(e) => e,
                Err(err) => return Err(ExchangeSerializationError(err, p)),
            };
            let id = ex.give_id().clone();
            let duplicated = map.insert(id.clone(), ex);
            if let Some(_) = duplicated {
                warn!(
                    "Duplicated exchange with duplicated id '{:?}' detected at path '{:?}'",
                    id,
                    p.clone()
                );
            }
        }
        Ok(FSMatcher { map })
    }
    fn matches<'a>(&'a self, id: Id) -> Option<&'a Exchange> {
        self.map.get(&id)
    }
}
