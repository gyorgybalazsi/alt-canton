//! §5's party-to-participant map, read from configuration today and from a
//! topology ledger later.
//!
//! `hosts` takes a sequence from the first line of code and ignores it. Canton
//! judges a confirmation request against topology as of the request's sequencing
//! time, and without the argument, adding versioning later would edit every call
//! site. The accessor lives here rather than in the synchronizer because
//! participants need the same map, to learn who else is an informee.

use crate::PartyId;
use std::collections::BTreeMap;

#[derive(Clone, Default, Debug)]
pub struct Topology {
    map: BTreeMap<PartyId, String>,
}

impl Topology {
    pub fn from_pairs(pairs: impl IntoIterator<Item = (PartyId, String)>) -> Topology {
        Topology { map: pairs.into_iter().collect() }
    }

    /// The participant hosting `party`, as of `seq`. The argument is ignored
    /// today and the signature is what keeps it addable. **No caller caches the
    /// answer for the process lifetime** — a cached map is correct only while
    /// topology never changes, which is what the topology ledger ends.
    pub fn hosts(&self, party: &PartyId, _seq: u64) -> Option<&str> {
        self.map.get(party).map(|s| s.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn topo() -> Topology {
        Topology::from_pairs([
            (PartyId("alice".into()), "participant-a".to_string()),
            (PartyId("bob".into()), "participant-b".to_string()),
        ])
    }

    #[test]
    fn a_party_maps_to_the_participant_hosting_it() {
        assert_eq!(topo().hosts(&PartyId("alice".into()), 0), Some("participant-a"));
    }

    #[test]
    fn a_party_the_map_does_not_name_has_no_host() {
        assert_eq!(topo().hosts(&PartyId("carol".into()), 0), None);
    }

    /// The sequence is ignored deliberately, and this says so. The day a
    /// topology ledger makes the answer move with the sequence, this test is
    /// what turns red and asks to be rewritten rather than deleted.
    #[test]
    fn the_answer_does_not_move_with_the_sequence_yet() {
        let t = topo();
        assert_eq!(t.hosts(&PartyId("alice".into()), 0),
                   t.hosts(&PartyId("alice".into()), 9_999));
    }
}
