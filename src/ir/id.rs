use std::fmt::Display;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::TextOrBytes;

const MAX_LEN: usize = 200;

const RESERVED_NAMES: [&str; 24] = [
    "con", "prn", "aux", "nul", "com0", "com1", "com2", "com3", "com4", "com5", "com6", "com7",
    "com8", "com9", "lpt0", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Clone, Hash)]
#[serde(try_from = "RawId", into = "RawId")]
pub struct Id(String);

#[derive(Debug, Error, PartialEq, Eq)]
pub enum InvalidId {
    #[error("invalid x-erm-id: the id is empty")]
    Empty,
    #[error(
        "invalid x-erm-id: {character:?} at index {index} is not a lowercase ASCII letter, a digit, '-', or '_'"
    )]
    ForbiddenCharacter { index: usize, character: char },
    #[error("invalid x-erm-id: the id has {length} characters, more than the {max} allowed", max = MAX_LEN)]
    TooLong { length: usize },
    #[error(
        "invalid x-erm-id: '{0}' is a name Windows reserves (con, prn, aux, nul, com0 to com9, lpt0 to lpt9)"
    )]
    ReservedName(String),
}

impl Id {
    pub fn parse(value: &[u8]) -> Result<Self, InvalidId> {
        if value.is_empty() {
            return Err(InvalidId::Empty);
        }
        let allowed = |b: &u8| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_');
        if let Some(index) = value.iter().position(|b| !allowed(b)) {
            let character = String::from_utf8_lossy(&value[index..])
                .chars()
                .next()
                .unwrap_or(char::REPLACEMENT_CHARACTER);
            return Err(InvalidId::ForbiddenCharacter { index, character });
        }
        if value.len() > MAX_LEN {
            return Err(InvalidId::TooLong {
                length: value.len(),
            });
        }
        let id: String = value.iter().copied().map(char::from).collect();
        if RESERVED_NAMES.contains(&id.as_str()) {
            Err(InvalidId::ReservedName(id))
        } else {
            Ok(Self(id))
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
    fn parse_names_the_rule_each_id_breaks() {
        use InvalidId::*;
        let forbidden = |index, character| ForbiddenCharacter { index, character };
        let too_long = "a".repeat(201);
        let cases = [
            ("", Empty),
            (&too_long, TooLong { length: 201 }),
            ("Foo", forbidden(0, 'F')),
            ("fooZ", forbidden(3, 'Z')),
            ("a/b", forbidden(1, '/')),
            ("a.b", forbidden(1, '.')),
            ("a b", forbidden(1, ' ')),
            ("a`", forbidden(1, '`')),
            ("z{", forbidden(1, '{')),
            ("9:", forbidden(1, ':')),
            ("é", forbidden(0, 'é')),
            ("con", ReservedName("con".into())),
            ("prn", ReservedName("prn".into())),
            ("aux", ReservedName("aux".into())),
            ("nul", ReservedName("nul".into())),
            ("com0", ReservedName("com0".into())),
            ("com9", ReservedName("com9".into())),
            ("lpt0", ReservedName("lpt0".into())),
            ("lpt9", ReservedName("lpt9".into())),
        ];
        for (id, reason) in cases {
            assert_eq!(Id::parse(id.as_bytes()), Err(reason), "{id:?}");
        }
        assert_eq!(
            Id::parse(b"ok\xff"),
            Err(forbidden(2, char::REPLACEMENT_CHARACTER))
        );
    }

    #[test]
    fn parse_reports_a_forbidden_character_before_the_length() {
        let id = format!("{}A", "a".repeat(200));
        assert_eq!(
            Id::parse(id.as_bytes()),
            Err(InvalidId::ForbiddenCharacter {
                index: 200,
                character: 'A'
            })
        );
    }

    #[test]
    fn keeps_the_recorded_ron_format() {
        let id = Id::parse(b"login").unwrap();
        assert_eq!(ron::to_string(&id).unwrap(), r#"(Text("login"))"#);
        assert_eq!(ron::from_str::<Id>(r#"(Text("login"))"#).unwrap(), id);
    }
}
