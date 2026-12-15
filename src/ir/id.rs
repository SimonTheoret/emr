use std::fmt::Display;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::TextOrBytes;

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Clone, Hash)]
#[serde(try_from = "RawId", into = "RawId")]
pub struct Id(String);

#[derive(Debug, Error, PartialEq, Eq)]
#[error(
    "invalid x-erm-id: an id has 1 to 200 characters, uses only lowercase ASCII letters, digits, '-' and '_', and is not a name Windows reserves (con, prn, aux, nul, com0 to com9, lpt0 to lpt9)"
)]
pub struct InvalidId;

impl Id {
    pub fn parse(value: &[u8]) -> Result<Self, InvalidId> {
        let allowed = |b: &u8| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_');
        let reserved = matches!(
            value,
            b"con"
                | b"prn"
                | b"aux"
                | b"nul"
                | [b'c', b'o', b'm', b'0'..=b'9']
                | [b'l', b'p', b't', b'0'..=b'9']
        );
        match str::from_utf8(value) {
            Ok(id) if (1..=200).contains(&id.len()) && value.iter().all(allowed) && !reserved => {
                Ok(Self(id.to_owned()))
            }
            _ => Err(InvalidId),
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename = "Id")]
struct RawId(TextOrBytes);

impl TryFrom<RawId> for Id {
    type Error = InvalidId;
    fn try_from(raw: RawId) -> Result<Self, InvalidId> {
        Self::parse(raw.0.as_ref())
    }
}

impl From<Id> for RawId {
    fn from(id: Id) -> Self {
        Self(id.0.into())
    }
}

impl Display for Id {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:#?}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_accepts_ids_inside_the_rule() {
        let longest = "a".repeat(200);
        for id in ["a", "az09-_", &longest, "com", "com10", "lpt", "conn"] {
            assert_eq!(Id::parse(id.as_bytes()).unwrap().as_str(), id);
        }
    }

    #[test]
    fn parse_rejects_ids_outside_the_rule() {
        let too_long = "a".repeat(201);
        for id in [
            "", &too_long, "Foo", "a/b", "a.b", "a b", "é", "con", "prn", "aux", "nul", "com0",
            "com9", "lpt0", "lpt9",
        ] {
            assert_eq!(Id::parse(id.as_bytes()), Err(InvalidId), "{id:?}");
        }
        assert_eq!(Id::parse(b"\xff"), Err(InvalidId));
    }

    #[test]
    fn keeps_the_recorded_ron_format() {
        let id = Id::parse(b"login").unwrap();
        assert_eq!(ron::to_string(&id).unwrap(), r#"(Text("login"))"#);
        assert_eq!(ron::from_str::<Id>(r#"(Text("login"))"#).unwrap(), id);
    }
}
