//! A domain: one ordering authority, and the synchronizer that runs it.
//!
//! **The name is opaque, and no hash reads it.** Piece 2a keeps a domain out of
//! every view hash and the root hash, because the envelope carries its own
//! unsigned preimage and a replayer would simply recompute a binding (the
//! multi-domain review, section 4.1). So a `DomainId` never goes through
//! `canon`. What it does is label a store's bookkeeping — a watermark, a cursor
//! and an offset per domain — and the domain each contract was created on.
//!
//! **Three characters are refused, for the flags that will carry it.** A domain
//! list is split on `,` and a map on `=`, and whitespace in a name is a typo
//! nothing downstream would report.

use std::fmt;

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct DomainId(String);

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum DomainIdError {
    Empty,
    Forbidden { name: String, ch: char },
}

impl fmt::Display for DomainIdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DomainIdError::Empty => write!(f, "a domain id is empty"),
            DomainIdError::Forbidden { name, ch } => {
                write!(f, "domain id {name:?} holds {ch:?}, which a domain id may not")
            }
        }
    }
}

impl std::error::Error for DomainIdError {}

impl DomainId {
    /// The domain a node runs when its configuration names none. Every command
    /// line written before piece 2 names none, so this is the domain it runs.
    pub const DEFAULT: &'static str = "default";

    /// The domain Layer 1's commit path writes. That path has one graph and no
    /// ordering authority, and a `Transaction` without a domain would fall
    /// outside the store's `(domain, offset)` uniqueness constraint, which
    /// Neo4j does not apply to a node missing either property.
    pub const LOCAL: &'static str = "local";

    pub fn new(name: impl Into<String>) -> Result<DomainId, DomainIdError> {
        let name = name.into();
        if name.is_empty() {
            return Err(DomainIdError::Empty);
        }
        if let Some(ch) = name.chars().find(|c| *c == ',' || *c == '=' || c.is_whitespace()) {
            return Err(DomainIdError::Forbidden { name, ch });
        }
        Ok(DomainId(name))
    }

    /// [`DomainId::DEFAULT`] as a value.
    pub fn default_domain() -> DomainId { DomainId(Self::DEFAULT.to_string()) }

    /// [`DomainId::LOCAL`] as a value.
    pub fn local() -> DomainId { DomainId(Self::LOCAL.to_string()) }

    pub fn as_str(&self) -> &str { &self.0 }
}

impl fmt::Display for DomainId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(&self.0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ordinary_name_is_accepted() {
        assert_eq!(DomainId::new("domain-a").unwrap().as_str(), "domain-a");
    }

    #[test]
    fn an_empty_name_is_refused() {
        assert_eq!(DomainId::new(""), Err(DomainIdError::Empty));
    }

    #[test]
    fn each_forbidden_character_is_refused() {
        for ch in [',', '=', ' ', '\t', '\n'] {
            let name = format!("a{ch}b");
            assert_eq!(
                DomainId::new(name.clone()),
                Err(DomainIdError::Forbidden { name, ch }),
                "{ch:?} should be refused"
            );
        }
    }

    #[test]
    fn the_two_named_domains_are_distinct_and_valid() {
        assert_ne!(DomainId::default_domain(), DomainId::local());
        assert_eq!(DomainId::new(DomainId::DEFAULT).unwrap(), DomainId::default_domain());
        assert_eq!(DomainId::new(DomainId::LOCAL).unwrap(), DomainId::local());
    }
}
