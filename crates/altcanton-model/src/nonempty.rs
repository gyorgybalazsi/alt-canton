//! A vector that cannot be empty.
//!
//! `Create.signatories`, `Exercise.actors`, and `Fetch.actors` are the required
//! authorizers of their actions. An empty set of them passes authorization
//! vacuously and leaves the action witnessed by nobody, so the union of the
//! participants' projections silently loses it. This type removes the
//! representation rather than adding a check, because two separate
//! implementations of that check already exist and a third could be added.
//!
//! It deliberately does NOT sort or deduplicate. `derive_contract_id` sorts
//! party sets when it hashes them, and `projection::dedup` handles duplicates.

use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;
use std::ops::Deref;

/// A `NonEmpty` was asked to hold nothing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct EmptySet;

impl fmt::Display for EmptySet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "party set must not be empty")
    }
}

impl std::error::Error for EmptySet {}

/// A `Vec<T>` carrying the guarantee that it holds at least one item.
///
/// The inner field is private: that privacy is the guarantee.
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
#[serde(transparent)]
pub struct NonEmpty<T>(Vec<T>);

impl<T> NonEmpty<T> {
    /// The only fallible constructor.
    pub fn new(v: Vec<T>) -> Result<Self, EmptySet> {
        if v.is_empty() { Err(EmptySet) } else { Ok(Self(v)) }
    }

    /// The single-item case, which cannot fail.
    pub fn one(x: T) -> Self {
        Self(vec![x])
    }

    /// Unwrap without cloning. Prefer `.to_vec()` (via `Deref`) when you only
    /// have a borrow.
    pub fn into_vec(self) -> Vec<T> {
        self.0
    }
}

impl<T> Deref for NonEmpty<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        &self.0
    }
}

impl<T> AsRef<[T]> for NonEmpty<T> {
    fn as_ref(&self) -> &[T] {
        &self.0
    }
}

impl<T> IntoIterator for NonEmpty<T> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<'a, T> IntoIterator for &'a NonEmpty<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

// Hand-written so the empty case is rejected on the way in. A derive would
// accept `[]` and break the guarantee the private field exists to hold.
impl<'de, T: Deserialize<'de>> Deserialize<'de> for NonEmpty<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Vec::<T>::deserialize(d)?;
        NonEmpty::new(v).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_rejects_an_empty_vec() {
        assert!(NonEmpty::new(Vec::<i32>::new()).is_err());
    }

    #[test]
    fn new_accepts_a_populated_vec() {
        let n = NonEmpty::new(vec![1, 2]).unwrap();
        assert_eq!(&*n, &[1, 2]);
    }

    #[test]
    fn one_is_infallible_and_holds_a_single_item() {
        let n = NonEmpty::one(7);
        assert_eq!(n.len(), 1);
        assert_eq!(n.first(), Some(&7));
    }

    #[test]
    fn deref_exposes_the_slice_api() {
        let n = NonEmpty::new(vec![1, 2, 3]).unwrap();
        assert_eq!(n.len(), 3);
        assert!(n.contains(&2));
        assert_eq!(n.iter().sum::<i32>(), 6);
    }

    #[test]
    fn to_vec_yields_a_plain_vec() {
        // `.to_vec()` is the conversion idiom every call site uses (spec §4),
        // so it is worth pinning that it reaches the slice method.
        let n = NonEmpty::new(vec![1, 2]).unwrap();
        let v: Vec<i32> = n.to_vec();
        assert_eq!(v, vec![1, 2]);
    }

    #[test]
    fn into_vec_unwraps_without_cloning() {
        assert_eq!(NonEmpty::new(vec![1, 2]).unwrap().into_vec(), vec![1, 2]);
    }

    #[test]
    fn into_iterator_yields_owned_items() {
        let n = NonEmpty::new(vec![1, 2]).unwrap();
        assert_eq!(n.into_iter().collect::<Vec<i32>>(), vec![1, 2]);
    }

    #[test]
    fn serializes_transparently_as_a_sequence() {
        let n = NonEmpty::new(vec![1, 2]).unwrap();
        assert_eq!(serde_json::to_string(&n).unwrap(), "[1,2]");
    }

    #[test]
    fn deserializes_a_populated_sequence() {
        let n: NonEmpty<i32> = serde_json::from_str("[1,2]").unwrap();
        assert_eq!(&*n, &[1, 2]);
    }

    #[test]
    fn deserializing_an_empty_sequence_fails() {
        // Nothing deserializes a Transaction today. This test is what keeps
        // the empty case rejected if something starts (spec §8).
        assert!(serde_json::from_str::<NonEmpty<i32>>("[]").is_err());
    }
}
