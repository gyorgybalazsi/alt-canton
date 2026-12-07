//! What the relay and its members agree on: the bytes each one signs, the member-key map, and the
//! wire's conversions to `altcanton_validation::batch`.
//!
//! **Both halves read this module.** The relay service lives in `altcanton-sync` and the submitter
//! lives here. A signed message built in two places could drift, and every store or fetch would
//! then fail with a signature error that names neither copy.

use altcanton_proto::relay_proto;
use altcanton_validation::batch::{Delivered, DeliveryProof, Members, Salt};
use altcanton_validation::Hash;
use solana_address::Address;
use std::collections::BTreeMap;

/// The prefix a submitter signs before a batch root, to store that batch.
pub const STORE_DS: &[u8] = b"altcanton-relay-store-v1";
/// The prefix a member signs before a root and its own id, to fetch its leaf.
pub const FETCH_DS: &[u8] = b"altcanton-relay-fetch-v1";
/// The prefix a member signs before a counter, its own id and a sequence, to acknowledge that it
/// will never need its own leaf below that sequence (issue #128's design, D4).
pub const ACK_DS: &[u8] = b"altcanton-relay-ack-v1";

/// The relay's three separators. **None may be a prefix of another**, or one signed message
/// could pass for another kind; `altcanton-validation`'s own check cannot see these, so the test
/// below runs the same rule over them.
pub const SEPARATORS: [&[u8]; 3] = [STORE_DS, FETCH_DS, ACK_DS];

/// What a submitter signs to store a batch.
pub fn store_message(root: &Hash) -> Vec<u8> {
    let mut m = STORE_DS.to_vec();
    m.extend_from_slice(&root.0);
    m
}

/// What a member signs to fetch its leaf. The id is the last field, so it needs no length prefix.
pub fn fetch_message(root: &Hash, member: &str) -> Vec<u8> {
    let mut m = FETCH_DS.to_vec();
    m.extend_from_slice(&root.0);
    m.extend_from_slice(member.as_bytes());
    m
}

/// What a member signs to acknowledge `next` on one domain: `ACK_DS ‖ counter ‖ member ‖ next`,
/// with `next` eight little-endian bytes.
///
/// **The counter binds the acknowledgement to one domain.** One participant key can serve two
/// chain domains, and an acknowledgement without it could be replayed from one domain's relay to
/// the other's, moving that relay's prune point past where the participant really is. The counter
/// and `next` have fixed widths, so the id between them needs no length prefix.
pub fn ack_message(counter: &Address, member: &str, next: u64) -> Vec<u8> {
    let mut m = ACK_DS.to_vec();
    m.extend_from_slice(counter.as_ref());
    m.extend_from_slice(member.as_bytes());
    m.extend_from_slice(&next.to_le_bytes());
    m
}

/// The receipt's length, which the ordering program pins.
pub const RECEIPT_LEN: usize = 72;

/// The receipt: `root ‖ submitter ‖ not_after`, the exact 72 bytes the ordering program pins.
/// `not_after` is little-endian, in microseconds since the Unix epoch, and the program refuses an
/// order whose record time is past it (issue #128's design, D1).
pub fn receipt_message(root: &Hash, submitter: &Address, not_after: i64) -> [u8; RECEIPT_LEN] {
    let mut m = [0u8; RECEIPT_LEN];
    m[..32].copy_from_slice(&root.0);
    m[32..64].copy_from_slice(submitter.as_ref());
    m[64..].copy_from_slice(&not_after.to_le_bytes());
    m
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum MemberKeysError {
    #[error("the member-key map names the empty id, which the broadcast leaf reserves")]
    EmptyId,
    #[error("the member-key map names {id} twice")]
    DuplicateId { id: String },
    #[error("the member-key map gives {key} to both {first} and {second}")]
    DuplicateKey { key: String, first: String, second: String },
}

/// Every member's id and its Solana public key. A reader maps a chain signer back to an id with
/// it, and the relay checks a signature against it.
///
/// **One key belongs to one id.** A key shared by two ids would let the chain attribute one
/// member's order to the other, so the map refuses it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberKeys {
    by_id: BTreeMap<String, Address>,
}

impl MemberKeys {
    pub fn new<S: Into<String>>(pairs: impl IntoIterator<Item = (S, Address)>)
        -> Result<MemberKeys, MemberKeysError>
    {
        let mut by_id: BTreeMap<String, Address> = BTreeMap::new();
        for (id, key) in pairs {
            let id = id.into();
            if id.is_empty() { return Err(MemberKeysError::EmptyId); }
            // Checked before the key search, so one pair given twice reports its duplicate id
            // rather than blaming itself for a shared key.
            if by_id.contains_key(&id) { return Err(MemberKeysError::DuplicateId { id }); }
            if let Some((first, _)) = by_id.iter().find(|(_, k)| **k == key) {
                return Err(MemberKeysError::DuplicateKey { key: key.to_string(), first: first.clone(),
                    second: id });
            }
            by_id.insert(id, key);
        }
        Ok(MemberKeys { by_id })
    }

    /// The batch commitment's member list. It cannot fail: the map already refused an empty id
    /// and a duplicate one, which are the two things `Members::new` refuses.
    pub fn members(&self) -> Members {
        Members::new(self.by_id.keys().cloned()).expect("MemberKeys refuses what Members refuses")
    }

    pub fn key_of(&self, id: &str) -> Option<&Address> { self.by_id.get(id) }

    pub fn id_of(&self, key: &Address) -> Option<&str> {
        self.by_id.iter().find(|(_, k)| *k == key).map(|(id, _)| id.as_str())
    }
}

impl MemberKeys {
    /// No member at all: the list before genesis, and what a node that knows none reads.
    pub fn empty() -> MemberKeys { MemberKeys { by_id: BTreeMap::new() } }

    /// Every id, in order.
    pub fn ids(&self) -> impl Iterator<Item = &str> { self.by_id.keys().map(String::as_str) }

    /// The keyed members of a topology state, as `Topology::members` lists them. A member with no
    /// key cannot sign an order, so it is left out; a chain domain's fold refuses one anyway (T3).
    ///
    /// **It cannot fail on a state the fold built**, which refuses a key two active members share.
    pub fn keyed(members: impl IntoIterator<Item = (String, Option<[u8; 32]>)>) -> MemberKeys {
        MemberKeys::new(members.into_iter().filter_map(|(id, key)| Some((id, Address::from(key?)))))
            .expect("the fold keeps member keys distinct")
    }
}

/// Where a chain node's member lists come from (piece 3). The topology ledger's owner implements
/// it: the participant's apply worker and the synchronizer's mediator each fold their own stream.
///
/// **Its answers are only good once folded far enough.** `members_at(seq)` is the state at
/// `seq`, which holds every topology transaction ordered before `seq` (T2), so it is final once
/// `folded()` has reached `seq - 1`. [`MemberView::wait`] is what waits for that.
pub trait MemberHistory: Send + Sync + 'static {
    /// The members as of `seq`.
    fn members_at(&self, seq: u64) -> MemberKeys;
    /// The last sequence this history has folded, if any.
    fn folded(&self) -> Option<u64>;
}

/// A fixed list: every sequence reads the same members, and every sequence is folded. A test, and
/// a tool that orders nothing but its own batches, use it.
struct Fixed(MemberKeys);

impl MemberHistory for Fixed {
    fn members_at(&self, _: u64) -> MemberKeys { self.0.clone() }
    fn folded(&self) -> Option<u64> { Some(u64::MAX) }
}

/// A shared handle on a [`MemberHistory`], which the reader, the submitter and the relay each
/// hold.
#[derive(Clone)]
pub struct MemberView(std::sync::Arc<dyn MemberHistory>);

impl std::fmt::Debug for MemberView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MemberView").field("folded", &self.0.folded()).finish()
    }
}

impl MemberView {
    pub fn new(history: impl MemberHistory) -> MemberView { MemberView(std::sync::Arc::new(history)) }

    /// A list that never changes, read at topology sequence 0.
    pub fn fixed(keys: MemberKeys) -> MemberView { MemberView::new(Fixed(keys)) }

    /// Whether the state at `seq` is final: every sequence before it is folded.
    pub fn ready(&self, seq: u64) -> bool {
        seq == 0 || self.0.folded().is_some_and(|f| f >= seq - 1)
    }

    /// The members as of `seq`, or `None` while a sequence before it is still unfolded.
    pub fn members_at(&self, seq: u64) -> Option<MemberKeys> {
        self.ready(seq).then(|| self.0.members_at(seq))
    }

    /// The members as of `seq`, once the history has folded far enough, waiting at most `wait`.
    /// The error names the last sequence folded.
    pub async fn wait(&self, seq: u64, wait: std::time::Duration) -> Result<MemberKeys, String> {
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            if let Some(keys) = self.members_at(seq) { return Ok(keys); }
            if tokio::time::Instant::now() >= deadline {
                return Err(format!("the topology has not folded through sequence {} within {wait:?}; \
                    the last it folded is {:?}", seq.saturating_sub(1), self.0.folded()));
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    }

    /// The freshest sequence a submitter can build a batch over, and its members (T8). It is the
    /// sequence after the last folded one, whose state is already final, and it is at most the
    /// batch's own sequence, which the chain assigns after it. A fixed list answers 0.
    pub fn head(&self) -> (u64, MemberKeys) {
        let seq = match self.0.folded() {
            Some(u64::MAX) | None => 0,
            Some(f) => f + 1,
        };
        (seq, self.0.members_at(seq))
    }
}

/// A wire value that does not decode into the batch commitment's types.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum WireError {
    #[error("a salt must be 32 bytes, and one was {0}")]
    SaltLength(usize),
    #[error("a hash must be 32 bytes, and one was {0}")]
    HashLength(usize),
    #[error("a public key must be 32 bytes, and one was {0}")]
    KeyLength(usize),
    #[error("a signature must be 64 bytes, and one was {0}")]
    SignatureLength(usize),
}

pub fn salt_of(b: &[u8]) -> Result<Salt, WireError> {
    b.try_into().map_err(|_| WireError::SaltLength(b.len()))
}

pub fn hash_of(b: &[u8]) -> Result<Hash, WireError> {
    Ok(Hash(b.try_into().map_err(|_| WireError::HashLength(b.len()))?))
}

pub fn key_of(b: &[u8]) -> Result<Address, WireError> {
    let a: [u8; 32] = b.try_into().map_err(|_| WireError::KeyLength(b.len()))?;
    Ok(Address::from(a))
}

pub fn signature_of(b: &[u8]) -> Result<solana_signature::Signature, WireError> {
    let a: [u8; 64] = b.try_into().map_err(|_| WireError::SignatureLength(b.len()))?;
    Ok(solana_signature::Signature::from(a))
}

pub fn leaf_to_wire(proof: &DeliveryProof) -> relay_proto::Leaf {
    relay_proto::Leaf {
        salt: proof.salt.to_vec(),
        envelopes: proof.envelopes.iter().map(|e| relay_proto::Delivered {
            broadcasts_before: e.broadcasts_before,
            recipients: e.recipients.clone(),
            payload: e.payload.clone(),
        }).collect(),
        siblings: proof.siblings.iter().map(|h| h.0.to_vec()).collect(),
    }
}

pub fn leaf_from_wire(leaf: relay_proto::Leaf) -> Result<DeliveryProof, WireError> {
    Ok(DeliveryProof {
        salt: salt_of(&leaf.salt)?,
        envelopes: leaf.envelopes.into_iter().map(|e| Delivered {
            broadcasts_before: e.broadcasts_before,
            recipients: e.recipients,
            payload: e.payload,
        }).collect(),
        siblings: leaf.siblings.iter().map(|s| hash_of(s)).collect::<Result<_, _>>()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rule `no_domain_separator_is_a_prefix_of_another` holds over the hashes, here over the
    /// relay's signed messages: a message under one separator never starts with another's.
    #[test]
    fn no_relay_separator_is_a_prefix_of_another() {
        for (i, a) in SEPARATORS.iter().enumerate() {
            for (j, b) in SEPARATORS.iter().enumerate() {
                if i != j {
                    assert!(!b.starts_with(a), "{} is a prefix of {}",
                        String::from_utf8_lossy(a), String::from_utf8_lossy(b));
                }
            }
        }
    }

    /// **The acknowledgement's bytes differ for each field**, so a signature over one counter,
    /// member or sequence passes for none other.
    #[test]
    fn an_acknowledgement_binds_its_counter_member_and_sequence() {
        let (c1, c2) = (Address::from([1u8; 32]), Address::from([2u8; 32]));
        let base = ack_message(&c1, "p1", 7);
        assert!(base.starts_with(ACK_DS));
        assert_ne!(base, ack_message(&c2, "p1", 7));
        assert_ne!(base, ack_message(&c1, "p2", 7));
        assert_ne!(base, ack_message(&c1, "p1", 8));
        assert_eq!(&base[base.len() - 8..], &7u64.to_le_bytes());
    }
}
