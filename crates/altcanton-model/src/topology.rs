//! §5's party-to-participant map, read from configuration today and from a
//! topology ledger later.
//!
//! `hosts` takes a sequence from the first line of code and ignores it. Canton
//! judges a confirmation request against topology as of the request's sequencing
//! time, and without the argument, adding versioning later would edit every call
//! site. The accessor lives here rather than in the synchronizer because
//! participants need the same map, to learn who else is an informee.

use crate::PartyId;
use std::collections::{BTreeMap, BTreeSet};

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

    /// Parse `alice=p1,bob=p2`. **The error names the pair and never a flag**:
    /// the synchronizer and the participant both read this map, and they spell
    /// their flags differently, so each caller prefixes its own name.
    ///
    /// **Neither half may be empty, and the failure it prevents is silent.** A
    /// submitter resolves a recipient through this map and addresses one
    /// envelope to the name it reads. No subscriber registers under `""`, and
    /// `addressed_to` treats an empty *recipient list* as a broadcast rather
    /// than an empty *name*, so `alice=` sends alice's view to nobody and the
    /// transaction only ends at the mediator's deadline. `=p1` is the same
    /// fault seen from the other side: an informee named `""`.
    pub fn parse(spec: &str) -> Result<Topology, String> {
        let pairs: Result<Vec<(PartyId, String)>, String> = spec
            .split(',')
            .map(|pair| {
                let (party, participant) = pair
                    .split_once('=')
                    .ok_or_else(|| format!("expected party=participant, got: {pair}"))?;
                if party.is_empty() {
                    return Err(format!("the party is empty in pair: {pair}"));
                }
                if participant.is_empty() {
                    return Err(format!("the participant is empty in pair: {pair}"));
                }
                Ok((PartyId(party.to_string()), participant.to_string()))
            })
            .collect();
        Ok(Topology::from_pairs(pairs?))
    }

    /// The parties this map assigns to `participant`, as of `seq`. The inverse
    /// of `hosts`, and §19's fourteenth point is what needs it: the subscribe
    /// check reads a participant's whole row, and `hosts` answers one party at
    /// a time.
    ///
    /// **A `BTreeSet`, because the comparison that reads it is over sets.**
    /// `--parties` is a comma-split string that neither sorts nor
    /// deduplicates, so a list comparison would refuse a correctly configured
    /// node that wrote its parties in another order.
    pub fn parties_of(&self, participant: &str, _seq: u64) -> BTreeSet<PartyId> {
        self.map
            .iter()
            .filter(|(_, p)| p.as_str() == participant)
            .map(|(party, _)| party.clone())
            .collect()
    }

    /// Whether this map assigns no party at all. `--party-map` is optional, and
    /// a node that serves submissions needs a real one.
    pub fn is_empty(&self) -> bool { self.map.is_empty() }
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

    #[test]
    fn parties_of_reads_the_row_a_participant_is_assigned() {
        let t = Topology::parse("alice=p1,bob=p2,carol=p1").unwrap();
        assert_eq!(
            t.parties_of("p1", 0),
            BTreeSet::from([PartyId("alice".into()), PartyId("carol".into())])
        );
    }

    /// A participant the map never names is assigned nothing. It is not an
    /// error: `--parties` is optional, and 3a's transport-only node declares
    /// no parties at all.
    #[test]
    fn a_participant_the_map_does_not_name_is_assigned_no_party() {
        let t = Topology::parse("alice=p1").unwrap();
        assert!(t.parties_of("p2", 0).is_empty());
    }

    #[test]
    fn parse_reads_every_pair() {
        let t = Topology::parse("alice=p1,bob=p2").unwrap();
        assert_eq!(t.hosts(&PartyId("alice".into()), 0), Some("p1"));
        assert_eq!(t.hosts(&PartyId("bob".into()), 0), Some("p2"));
    }

    /// The error names the pair and not the flag. Two binaries read this
    /// parser and they spell their flags differently, so each caller prefixes
    /// its own name.
    #[test]
    fn parse_refuses_a_pair_with_no_equals_sign() {
        let err = Topology::parse("alice=p1,bob").unwrap_err();
        assert!(err.contains("bob"), "{err}");
    }

    /// A participant named `""` is addressable by nobody, so the envelope a
    /// submitter builds from it reaches nobody and the transaction ends at the
    /// mediator's deadline with nothing saying why. The parser refuses it here
    /// instead, where the message can name the pair.
    #[test]
    fn parse_refuses_a_pair_whose_participant_is_empty() {
        let err = Topology::parse("alice=p1,bob=").unwrap_err();
        assert!(err.contains("bob="), "{err}");
    }

    /// The same fault seen from the other side: an informee named `""`.
    #[test]
    fn parse_refuses_a_pair_whose_party_is_empty() {
        let err = Topology::parse("=p1").unwrap_err();
        assert!(err.contains("=p1"), "{err}");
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
