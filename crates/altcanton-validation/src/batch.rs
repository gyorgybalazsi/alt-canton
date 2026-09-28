//! The batch commitment of the Solana ordering design: one Merkle leaf per member.
//!
//! A chain orders a 32-byte root and a relay delivers the payloads. A member checks what the relay
//! hands it against that root, so the relay can withhold a batch but cannot alter one.
//!
//! **Every configured member has a leaf in every batch, at a position its id fixes.** A member
//! with no envelopes gets an empty leaf, so no proof of absence exists, and every verifier derives
//! a leaf's position and the tree's size from its own member list. A proof therefore reveals
//! nothing about how many recipients a batch has, and it cannot claim another position or shape.
//!
//! **Each leaf hashes a random salt**, which the submitter chooses and only that leaf's member
//! receives. A sibling hash in a proof then says nothing about the leaf behind it, even for an
//! empty leaf whose id is public. The broadcast leaf's salt reaches every member, because every
//! member checks that leaf.
//!
//! **An envelope records how many broadcasts precede it, not its place in the batch.** A global
//! position would tell every member how many envelopes the batch holds. The broadcasts-before count
//! is enough to rebuild a member's own envelopes interleaved with the broadcasts, which is all a
//! member receives, and it says nothing about any other member's envelopes.

use crate::hash::{hash_with, Hash, BATCH_DS, BATCH_LEAF_DS, BATCH_NODE_DS};
use altcanton_model::canon::{put_bytes, put_str, put_u32, put_u64};

/// The broadcast leaf's key. An envelope with no recipients is a broadcast, as `SequencedMessage`
/// already defines it, and every broadcast envelope sits in this leaf.
pub const BROADCAST: &str = "";

/// A leaf's salt. The submitter draws one per leaf, per batch.
pub type Salt = [u8; 32];

/// One envelope as a member receives it. `broadcasts_before` is the number of broadcast envelopes
/// that precede it in the batch; a broadcast's own is its index among the broadcasts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delivered {
    pub broadcasts_before: u32,
    pub recipients: Vec<String>,
    pub payload: Vec<u8>,
}

/// What a relay returns for one member's leaf. The member's own id and member list supply the
/// position, so the proof carries none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeliveryProof {
    pub salt: Salt,
    pub envelopes: Vec<Delivered>,
    pub siblings: Vec<Hash>,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum BatchError {
    #[error("the member list names the empty id, which the broadcast leaf reserves")]
    EmptyMember,
    #[error("the member list names {member} twice")]
    DuplicateMember { member: String },
    #[error("a batch over {leaves} leaves needs {leaves} salts, and {salts} were given")]
    SaltCount { leaves: usize, salts: usize },
    #[error("envelope {envelope} names the empty recipient, which the broadcast leaf reserves")]
    EmptyRecipient { envelope: u32 },
    #[error("envelope {envelope} names {recipient}, who is not a member")]
    UnknownRecipient { envelope: u32, recipient: String },
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ProofError {
    #[error("{recipient} is not a member, so no leaf of this batch is theirs")]
    NotAMember { recipient: String },
    #[error("the proof does not hash to the ordered root")]
    RootMismatch,
    #[error("the proof's sibling count does not fit this member list's tree")]
    WrongPathLength,
    #[error("the delivered envelopes' broadcasts-before counts are not in batch order")]
    OutOfOrder,
    #[error("delivered envelope {index} is not addressed to this leaf's member")]
    NotAddressed { index: u32 },
    #[error("an envelope counts {count} broadcasts before it, and the broadcast leaf holds {broadcasts}")]
    BeyondBroadcasts { count: u32, broadcasts: u32 },
}

/// The configured members, sorted, with the broadcast key first. The root commits to the whole
/// list, so a node holding any other list fails every delivery rather than accepting one.
///
/// **The root also commits to the topology sequence the list was read at** (piece 3, T8). A batch
/// is built before the chain assigns its sequence, so its member list is the one of an earlier
/// state, and every verifier needs to know which. `new` reads at 0, which is also what every
/// fixed list reads at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Members {
    leaves: Vec<String>,
    topology_seq: u64,
}

impl Members {
    pub fn new<S: Into<String>>(ids: impl IntoIterator<Item = S>) -> Result<Members, BatchError> {
        let mut sorted: Vec<String> = ids.into_iter().map(Into::into).collect();
        sorted.sort();
        for pair in sorted.windows(2) {
            if pair[0] == pair[1] { return Err(BatchError::DuplicateMember { member: pair[0].clone() }); }
        }
        if sorted.first().is_some_and(|m| m == BROADCAST) { return Err(BatchError::EmptyMember); }
        let mut leaves = vec![BROADCAST.to_string()];
        leaves.extend(sorted);
        Ok(Members { leaves, topology_seq: 0 })
    }

    /// The same list, read at topology sequence `seq`.
    pub fn at(mut self, seq: u64) -> Members {
        self.topology_seq = seq;
        self
    }

    pub fn topology_seq(&self) -> u64 { self.topology_seq }

    /// The number of leaves: every member, plus the broadcast leaf.
    pub fn leaf_count(&self) -> usize { self.leaves.len() }

    /// A key's leaf position. The broadcast key sorts before every member id, so it is always 0.
    pub fn position_of(&self, key: &str) -> Option<usize> {
        self.leaves.binary_search_by(|l| l.as_str().cmp(key)).ok()
    }
}

/// A batch's leaves and every level of its tree, built once so each proof is a lookup.
pub struct Batch {
    members: Members,
    leaves: Vec<(Salt, Vec<Delivered>)>,
    levels: Vec<Vec<Hash>>,
}

impl Batch {
    /// `salts` holds one salt per leaf, in `members`' leaf order. `envelopes` are in batch order,
    /// each as its recipient list and its payload.
    pub fn new<'a>(
        members: &Members,
        salts: &[Salt],
        envelopes: impl IntoIterator<Item = (&'a [String], &'a [u8])>,
    ) -> Result<Batch, BatchError> {
        if salts.len() != members.leaf_count() {
            return Err(BatchError::SaltCount { leaves: members.leaf_count(), salts: salts.len() });
        }
        let mut leaves: Vec<(Salt, Vec<Delivered>)> = salts.iter().map(|s| (*s, Vec::new())).collect();
        let mut broadcasts = 0u32;
        for (i, (recipients, payload)) in envelopes.into_iter().enumerate() {
            let envelope = i as u32;
            let delivered = Delivered { broadcasts_before: broadcasts, recipients: recipients.to_vec(),
                payload: payload.to_vec() };
            if recipients.is_empty() {
                leaves[0].1.push(delivered);
                broadcasts += 1;
                continue;
            }
            for (j, r) in recipients.iter().enumerate() {
                if r.is_empty() { return Err(BatchError::EmptyRecipient { envelope }); }
                let at = members.position_of(r)
                    .ok_or_else(|| BatchError::UnknownRecipient { envelope, recipient: r.clone() })?;
                // A recipient named twice in one envelope receives it once.
                if !recipients[..j].contains(r) {
                    leaves[at].1.push(delivered.clone());
                }
            }
        }
        Batch::from_leaves(members, leaves)
    }

    /// A batch from its leaves, one per leaf in `members`' order, each a salt and the envelopes it
    /// delivers. [`Batch::new`] builds the leaves from a batch's envelopes and calls this.
    ///
    /// **It is public so a test can build what no honest submitter can**: a leaf whose
    /// broadcasts-before count exceeds the broadcast leaf's length, which only a submitter colluding
    /// with the relay can order. It checks nothing about the leaves but their number; `verify` and
    /// `interleave` are what refuse a bad one.
    pub fn from_leaves(members: &Members, leaves: Vec<(Salt, Vec<Delivered>)>) -> Result<Batch, BatchError> {
        if leaves.len() != members.leaf_count() {
            return Err(BatchError::SaltCount { leaves: members.leaf_count(), salts: leaves.len() });
        }
        let mut levels = vec![leaves.iter().zip(&members.leaves)
            .map(|((salt, env), key)| leaf_hash(key, salt, env)).collect::<Vec<_>>()];
        while levels.last().unwrap().len() > 1 {
            let next = levels.last().unwrap().chunks(2)
                .map(|pair| match pair { [l, r] => node_hash(l, r), [one] => *one, _ => unreachable!() })
                .collect();
            levels.push(next);
        }
        Ok(Batch { members: members.clone(), leaves, levels })
    }

    pub fn root(&self) -> Hash {
        root_hash(&self.members, self.levels.last().unwrap()[0])
    }

    /// The proof for one key's leaf, or `None` for a key that is not a member.
    pub fn prove(&self, key: &str) -> Option<DeliveryProof> {
        let i = self.members.position_of(key)?;
        let (salt, envelopes) = &self.leaves[i];
        Some(DeliveryProof { salt: *salt, envelopes: envelopes.clone(), siblings: self.siblings(i) })
    }

    /// Bottom-up. A level's last node with no partner is promoted and contributes no sibling.
    fn siblings(&self, mut i: usize) -> Vec<Hash> {
        let mut out = Vec::new();
        for level in &self.levels[..self.levels.len() - 1] {
            if i % 2 == 1 { out.push(level[i - 1]); } else if i + 1 < level.len() { out.push(level[i + 1]); }
            i /= 2;
        }
        out
    }
}

/// The envelopes `proof` delivers to `key`, once they are proven against `root`. An empty leaf
/// delivers none.
pub fn verify(root: &Hash, members: &Members, key: &str, proof: &DeliveryProof)
    -> Result<Vec<Delivered>, ProofError>
{
    let index = members.position_of(key)
        .ok_or_else(|| ProofError::NotAMember { recipient: key.to_string() })?;
    if key == BROADCAST {
        // The broadcast leaf counts its own envelopes: the n-th has n broadcasts before it.
        for (i, e) in proof.envelopes.iter().enumerate() {
            if e.broadcasts_before != i as u32 { return Err(ProofError::OutOfOrder); }
        }
    } else {
        for pair in proof.envelopes.windows(2) {
            if pair[0].broadcasts_before > pair[1].broadcasts_before { return Err(ProofError::OutOfOrder); }
        }
    }
    for (i, e) in proof.envelopes.iter().enumerate() {
        let addressed = if key == BROADCAST { e.recipients.is_empty() }
            else { e.recipients.iter().any(|r| r == key) };
        if !addressed { return Err(ProofError::NotAddressed { index: i as u32 }); }
    }
    let tree = fold(leaf_hash(key, &proof.salt, &proof.envelopes), index, members.leaf_count(),
        &proof.siblings)?;
    if root_hash(members, tree) != *root { return Err(ProofError::RootMismatch); }
    Ok(proof.envelopes.clone())
}

/// A member's envelopes merged with the broadcasts, in the order the batch holds them, which is the
/// order the in-memory sequencer delivers today. Pass each list after `verify` has accepted it.
///
/// **An own envelope with count `k` comes before broadcast `k`.** It had exactly `k` broadcasts
/// before it, so broadcast `k` was not one of them. The mediator's verdict batch is this tie: each
/// verdict counts 0 and the settlement notice is broadcast 0, and the sequencer delivers the verdict
/// first. `run.rs` handles the other order too (issue #120's test), so the rule is about delivering
/// what the sequencer delivers, not about a consumer that needs it.
///
/// `verify` checks one leaf at a time, so only here can a count above the broadcast leaf's length
/// be seen. A submitter colluding with the relay could order such a leaf.
pub fn interleave(own: &[Delivered], broadcasts: &[Delivered]) -> Result<Vec<Delivered>, ProofError> {
    let mut out = Vec::with_capacity(own.len() + broadcasts.len());
    let mut mine = own.iter().peekable();
    for (k, broadcast) in broadcasts.iter().enumerate() {
        while let Some(e) = mine.next_if(|e| e.broadcasts_before as usize <= k) { out.push(e.clone()); }
        out.push(broadcast.clone());
    }
    for e in mine {
        if e.broadcasts_before as usize > broadcasts.len() {
            return Err(ProofError::BeyondBroadcasts { count: e.broadcasts_before,
                broadcasts: broadcasts.len() as u32 });
        }
        out.push(e.clone());
    }
    Ok(out)
}

/// The tree hash a leaf reaches along its path. The index and the leaf count fix each step's
/// direction, and the verifier supplies both.
fn fold(leaf: Hash, index: usize, leaf_count: usize, siblings: &[Hash]) -> Result<Hash, ProofError> {
    let (mut h, mut i, mut n) = (leaf, index, leaf_count);
    let mut next = siblings.iter();
    while n > 1 {
        if i % 2 == 1 {
            h = node_hash(next.next().ok_or(ProofError::WrongPathLength)?, &h);
        } else if i + 1 < n {
            h = node_hash(&h, next.next().ok_or(ProofError::WrongPathLength)?);
        }
        i /= 2;
        n = n.div_ceil(2);
    }
    if next.next().is_some() { return Err(ProofError::WrongPathLength); }
    Ok(h)
}

/// The key, then the salt, then the envelopes. The salt is fixed-width, so it needs no prefix.
fn leaf_hash(key: &str, salt: &Salt, envelopes: &[Delivered]) -> Hash {
    let mut out = Vec::new();
    // Accept: no test pins the key. The root commits to the member list, and the verifier derives
    // the position from that list, so a leaf is already bound to one member; the key is defence.
    put_str(&mut out, key);
    out.extend_from_slice(salt);
    // Accept: no test pins this count. The recipient count below makes each record
    // self-delimiting, so this one is defence, the disposition `hash.rs` gives
    // `root_hash_from_parts`'s count.
    put_u32(&mut out, envelopes.len() as u32);
    for e in envelopes {
        put_u32(&mut out, e.broadcasts_before);
        // Load-bearing: without it, one leaf's bytes re-split into other envelopes, and
        // `a_re_split_of_one_leafs_bytes_fails_the_root` pins it.
        put_u32(&mut out, e.recipients.len() as u32);
        for r in &e.recipients { put_str(&mut out, r); }
        put_bytes(&mut out, &e.payload);
    }
    hash_with(BATCH_LEAF_DS, &out)
}

fn node_hash(left: &Hash, right: &Hash) -> Hash {
    let mut out = Vec::new();
    put_bytes(&mut out, &left.0);
    put_bytes(&mut out, &right.0);
    hash_with(BATCH_NODE_DS, &out)
}

/// The root commits to every leaf's key, so a verifier holding any other member list rejects the
/// proof, even one whose own position and leaf count agree. `a_proof_from_another_member_list_fails`
/// pins it.
fn root_hash(members: &Members, tree: Hash) -> Hash {
    let mut out = Vec::new();
    // Accept: no test pins this count. The design has the root commit to the leaf count, and the
    // key list the verifier supplies already fixes it.
    put_u32(&mut out, members.leaves.len() as u32);
    for key in &members.leaves { put_str(&mut out, key); }
    put_u64(&mut out, members.topology_seq);
    put_bytes(&mut out, &tree.0);
    hash_with(BATCH_DS, &out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> { v.iter().map(|x| x.to_string()).collect() }

    /// Four members and the broadcast leaf make five leaves, so the last one is promoted.
    fn members() -> Members { Members::new(["p3", "p1", "p4", "p2"]).unwrap() }

    /// A distinct, non-zero salt per leaf, so no salt equals what a dropped salt would read as.
    fn salts(n: usize) -> Vec<Salt> { (0..n).map(|i| [i as u8 + 1; 32]).collect() }

    /// The shared fixture: an envelope with two recipients listed out of order, two broadcasts, a
    /// member with two envelopes, non-zero broadcasts-before counts, and `p4`, a member with no
    /// envelopes. Ten tests build their own batch or their own delivered lists, and each says why.
    fn fixture() -> Vec<(Vec<String>, Vec<u8>)> {
        vec![
            (s(&["p2", "p1"]), b"to p1 and p2".to_vec()),
            (s(&[]), b"broadcast one".to_vec()),
            (s(&["p1"]), b"to p1".to_vec()),
            (s(&["p3"]), b"to p3".to_vec()),
            (s(&[]), b"broadcast two".to_vec()),
        ]
    }

    fn batch_of(m: &Members, envelopes: &[(Vec<String>, Vec<u8>)]) -> Batch {
        Batch::new(m, &salts(m.leaf_count()), envelopes.iter().map(|(r, p)| (r.as_slice(), p.as_slice())))
            .unwrap()
    }

    fn before(delivered: &[Delivered]) -> Vec<u32> { delivered.iter().map(|d| d.broadcasts_before).collect() }

    fn proof(b: &Batch, key: &str) -> DeliveryProof { b.prove(key).unwrap() }

    #[test]
    fn each_member_receives_exactly_its_envelopes_in_batch_order() {
        let m = members();
        let b = batch_of(&m, &fixture());
        let root = b.root();
        assert_eq!(before(&verify(&root, &m, "p1", &proof(&b, "p1")).unwrap()), vec![0, 1]);
        assert_eq!(before(&verify(&root, &m, "p2", &proof(&b, "p2")).unwrap()), vec![0]);
        assert_eq!(before(&verify(&root, &m, "p3", &proof(&b, "p3")).unwrap()), vec![1]);
        assert_eq!(verify(&root, &m, "p4", &proof(&b, "p4")), Ok(vec![]));
        let broadcast = verify(&root, &m, BROADCAST, &proof(&b, BROADCAST)).unwrap();
        assert_eq!(before(&broadcast), vec![0, 1]);
        assert_eq!(broadcast[1].payload, b"broadcast two".to_vec());
        let p1 = verify(&root, &m, "p1", &proof(&b, "p1")).unwrap();
        assert_eq!(p1[0].recipients, s(&["p2", "p1"]));
        assert_eq!(p1[1].payload, b"to p1".to_vec());
    }

    /// Its own shape: no envelope at all, so every leaf is empty.
    #[test]
    fn an_empty_batch_proves_an_empty_leaf_for_every_member() {
        let m = members();
        let b = batch_of(&m, &[]);
        for key in [BROADCAST, "p1", "p2", "p3", "p4"] {
            assert_eq!(verify(&b.root(), &m, key, &proof(&b, key)), Ok(vec![]));
        }
        assert_ne!(b.root(), batch_of(&m, &fixture()).root());
    }

    /// Its own shape: one envelope naming one member twice.
    #[test]
    fn a_recipient_named_twice_in_one_envelope_receives_it_once() {
        let m = members();
        let b = batch_of(&m, &[(s(&["p1", "p1"]), b"x".to_vec())]);
        assert_eq!(before(&verify(&b.root(), &m, "p1", &proof(&b, "p1")).unwrap()), vec![0]);
    }

    /// T8: the root commits to the topology sequence its list was read at, so a verifier that
    /// reads the same list at another sequence fails, rather than proving a delivery.
    #[test]
    fn the_root_commits_to_the_topology_sequence_of_its_member_list() {
        let at_7 = members().at(7);
        let b = batch_of(&at_7, &fixture());
        assert_eq!(verify(&b.root(), &at_7, "p1", &proof(&b, "p1")).map(|d| d.len()), Ok(2));
        assert_eq!(verify(&b.root(), &members().at(8), "p1", &proof(&b, "p1")), Err(ProofError::RootMismatch));
        assert_eq!(verify(&b.root(), &members(), "p1", &proof(&b, "p1")), Err(ProofError::RootMismatch));
    }

    #[test]
    fn a_member_list_naming_the_broadcast_key_or_a_member_twice_is_refused() {
        assert_eq!(Members::new(["p1", ""]), Err(BatchError::EmptyMember));
        assert_eq!(Members::new(["p2", "p1", "p2"]), Err(BatchError::DuplicateMember { member: "p2".into() }));
    }

    /// Its own shape: no envelope, because the salt count is checked before any envelope is read.
    #[test]
    fn a_batch_with_the_wrong_number_of_salts_is_refused() {
        let m = members();
        let err = Batch::new(&m, &salts(4), std::iter::empty()).err();
        assert_eq!(err, Some(BatchError::SaltCount { leaves: 5, salts: 4 }));
    }

    /// `from_leaves` counts the leaves itself, because `new` is not its only caller: `new` checks
    /// the salts before it builds a leaf, so its own test cannot reach this check. The whole leaf list
    /// gives `new`'s root.
    #[test]
    fn a_batch_from_leaves_checks_their_number_and_matches_new() {
        let m = members();
        let b = batch_of(&m, &fixture());
        let leaves: Vec<(Salt, Vec<Delivered>)> = [BROADCAST, "p1", "p2", "p3", "p4"].iter()
            .map(|key| { let p = proof(&b, key); (p.salt, p.envelopes) }).collect();
        assert_eq!(Batch::from_leaves(&m, leaves.clone()).unwrap().root(), b.root());
        assert_eq!(Batch::from_leaves(&m, leaves[..4].to_vec()).err(),
            Some(BatchError::SaltCount { leaves: 5, salts: 4 }));
    }

    /// Its own shape: the fixture names no empty recipient, so this batch adds one.
    #[test]
    fn an_envelope_naming_the_broadcast_key_is_refused() {
        let m = members();
        let envelopes = [(s(&["p1"]), b"x".to_vec()), (s(&["p2", ""]), b"y".to_vec())];
        let err = Batch::new(&m, &salts(5), envelopes.iter().map(|(r, p)| (r.as_slice(), p.as_slice()))).err();
        assert_eq!(err, Some(BatchError::EmptyRecipient { envelope: 1 }));
    }

    /// Its own shape: the fixture names no stranger, so this batch adds one.
    #[test]
    fn an_envelope_naming_a_stranger_is_refused() {
        let m = members();
        let envelopes = [(s(&["p1"]), b"x".to_vec()), (s(&["p9"]), b"y".to_vec())];
        let err = Batch::new(&m, &salts(5), envelopes.iter().map(|(r, p)| (r.as_slice(), p.as_slice()))).err();
        assert_eq!(err, Some(BatchError::UnknownRecipient { envelope: 1, recipient: "p9".into() }));
    }

    #[test]
    fn a_stranger_gets_no_proof_and_verifies_none() {
        let m = members();
        let b = batch_of(&m, &fixture());
        assert_eq!(b.prove("p9"), None);
        assert_eq!(verify(&b.root(), &m, "p9", &proof(&b, "p1")),
            Err(ProofError::NotAMember { recipient: "p9".into() }));
    }

    #[test]
    fn a_changed_payload_fails_the_root() {
        let (m, b) = (members(), batch_of(&members(), &fixture()));
        let mut p = proof(&b, "p1");
        p.envelopes[1].payload = b"to p1, altered".to_vec();
        assert_eq!(verify(&b.root(), &m, "p1", &p), Err(ProofError::RootMismatch));
    }

    /// The change keeps the leaf's counts non-decreasing, so the order check cannot be what catches it.
    #[test]
    fn a_changed_broadcasts_before_count_fails_the_root() {
        let (m, b) = (members(), batch_of(&members(), &fixture()));
        let mut p = proof(&b, "p1");
        p.envelopes[1].broadcasts_before = 2;
        assert_eq!(verify(&b.root(), &m, "p1", &p), Err(ProofError::RootMismatch));
    }

    #[test]
    fn a_dropped_envelope_fails_the_root() {
        let (m, b) = (members(), batch_of(&members(), &fixture()));
        let mut p = proof(&b, "p1");
        p.envelopes.pop();
        assert_eq!(verify(&b.root(), &m, "p1", &p), Err(ProofError::RootMismatch));
    }

    /// The replacement keeps the list's length, so the count before the names cannot be what
    /// catches it.
    #[test]
    fn a_changed_recipient_list_fails_the_root() {
        let (m, b) = (members(), batch_of(&members(), &fixture()));
        let mut p = proof(&b, "p1");
        p.envelopes[0].recipients = s(&["p3", "p1"]);
        assert_eq!(verify(&b.root(), &m, "p1", &p), Err(ProofError::RootMismatch));
    }

    #[test]
    fn a_changed_salt_fails_the_root() {
        let (m, b) = (members(), batch_of(&members(), &fixture()));
        let mut p = proof(&b, "p1");
        p.salt = [0u8; 32];
        assert_eq!(verify(&b.root(), &m, "p1", &p), Err(ProofError::RootMismatch));
    }

    /// `p2`'s only envelope also names `p1`, so it passes the addressing check for `p1`. The
    /// position `p1`'s member list gives it is what the moved leaf fails against.
    #[test]
    fn another_members_proof_fails_the_root() {
        let (m, b) = (members(), batch_of(&members(), &fixture()));
        assert_eq!(verify(&b.root(), &m, "p1", &proof(&b, "p2")), Err(ProofError::RootMismatch));
    }

    /// Without the recipient count, `{0, [p1, x], y}` then `{0, [p1], "w"}` and `{0, [p1], "x"}`
    /// then `{10, [p1], tail}` write the same bytes, with the same envelope count. The first field of
    /// each is its broadcasts-before count. `y` is chosen to
    /// read as a second recipient and a length prefix that swallows the honest second envelope.
    #[test]
    fn a_re_split_of_one_leafs_bytes_fails_the_root() {
        let m = Members::new(["p1", "x"]).unwrap();
        let y = vec![0, 0, 0, 2, b'p', b'1', 0, 0, 0, 15];
        let b = batch_of(&m, &[(s(&["p1", "x"]), y), (s(&["p1"]), b"w".to_vec())]);
        let mut p = proof(&b, "p1");
        let tail = vec![0, 0, 0, 0, 0, 0, 0, 2, b'p', b'1', 0, 0, 0, 1, b'w'];
        p.envelopes = vec![
            Delivered { broadcasts_before: 0, recipients: s(&["p1"]), payload: b"x".to_vec() },
            Delivered { broadcasts_before: 10, recipients: s(&["p1"]), payload: tail },
        ];
        assert_eq!(verify(&b.root(), &m, "p1", &p), Err(ProofError::RootMismatch));
    }

    #[test]
    fn a_members_envelopes_out_of_batch_order_are_refused() {
        let (m, b) = (members(), batch_of(&members(), &fixture()));
        let mut p = proof(&b, "p1");
        p.envelopes.swap(0, 1);
        assert_eq!(verify(&b.root(), &m, "p1", &p), Err(ProofError::OutOfOrder));
    }

    /// The broadcast leaf's counts must be exactly 0, 1, 2 and so on. `[0, 2]` is still increasing,
    /// so only the exact rule catches it.
    #[test]
    fn a_broadcast_leaf_that_skips_a_count_is_refused() {
        let (m, b) = (members(), batch_of(&members(), &fixture()));
        let mut p = proof(&b, BROADCAST);
        p.envelopes[1].broadcasts_before = 2;
        assert_eq!(verify(&b.root(), &m, BROADCAST, &p), Err(ProofError::OutOfOrder));
    }

    #[test]
    fn an_envelope_not_addressed_to_the_member_is_refused() {
        let (m, b) = (members(), batch_of(&members(), &fixture()));
        let mut p = proof(&b, "p1");
        p.envelopes[1].recipients = s(&["p3"]);
        assert_eq!(verify(&b.root(), &m, "p1", &p), Err(ProofError::NotAddressed { index: 1 }));
    }

    /// The broadcast leaf is the other half of the addressing rule: it holds only envelopes with
    /// no recipients.
    #[test]
    fn an_addressed_envelope_in_the_broadcast_leaf_is_refused() {
        let (m, b) = (members(), batch_of(&members(), &fixture()));
        let mut p = proof(&b, BROADCAST);
        p.envelopes[0].recipients = s(&["p1"]);
        assert_eq!(verify(&b.root(), &m, BROADCAST, &p), Err(ProofError::NotAddressed { index: 0 }));
    }

    #[test]
    fn a_path_with_a_sibling_too_many_or_too_few_is_refused() {
        let (m, b) = (members(), batch_of(&members(), &fixture()));
        let mut p = proof(&b, "p1");
        let extra = p.siblings[0];
        p.siblings.push(extra);
        assert_eq!(verify(&b.root(), &m, "p1", &p), Err(ProofError::WrongPathLength));
        p.siblings.truncate(1);
        assert_eq!(verify(&b.root(), &m, "p1", &p), Err(ProofError::WrongPathLength));
    }

    /// A proof built over one member list does not verify against another. The longer list keeps
    /// `p1`'s path, and the same-length list keeps `p1`'s position and the leaf count, so only the
    /// root's commitment to the keys refuses either.
    #[test]
    fn a_proof_from_another_member_list_fails() {
        let m = members();
        let b = batch_of(&m, &fixture());
        let wider = Members::new(["p1", "p2", "p3", "p4", "p5"]).unwrap();
        assert_eq!(verify(&b.root(), &wider, "p1", &proof(&b, "p1")), Err(ProofError::RootMismatch));
        let renamed = Members::new(["p1", "p2", "p3", "p5"]).unwrap();
        assert_eq!(verify(&b.root(), &renamed, "p1", &proof(&b, "p1")), Err(ProofError::RootMismatch));
    }

    /// Five leaves: `p4` at index 4 has no partner at the first two levels.
    #[test]
    fn the_promoted_leaf_proves_with_one_sibling() {
        let (m, b) = (members(), batch_of(&members(), &fixture()));
        let p = proof(&b, "p4");
        assert_eq!(p.siblings.len(), 1);
        assert_eq!(verify(&b.root(), &m, "p4", &p), Ok(vec![]));
    }

    /// What the in-memory sequencer's `addressed_to` delivers to `key`: the batch's envelopes that
    /// name it or name nobody, in batch order.
    fn addressed_to(envelopes: &[(Vec<String>, Vec<u8>)], key: &str) -> Vec<Vec<u8>> {
        envelopes.iter().filter(|(r, _)| r.is_empty() || r.iter().any(|x| x == key))
            .map(|(_, p)| p.clone()).collect()
    }

    fn merged(b: &Batch, m: &Members, key: &str) -> Vec<Vec<u8>> {
        let own = verify(&b.root(), m, key, &proof(b, key)).unwrap();
        let broadcasts = verify(&b.root(), m, BROADCAST, &proof(b, BROADCAST)).unwrap();
        interleave(&own, &broadcasts).unwrap().into_iter().map(|d| d.payload).collect()
    }

    /// Every member's merge reproduces the sequencer's order, for the fixture and for a batch with no
    /// broadcast at all. `p1`, `p2` and `p3` each hold a tie in the fixture: an own envelope counting
    /// as many broadcasts as a broadcast's index. The second batch is every envelope past the last
    /// broadcast, which is the shape of a confirmation request.
    #[test]
    fn interleave_reproduces_the_order_the_sequencer_delivers() {
        let m = members();
        let no_broadcast = vec![(s(&["p1"]), b"view one".to_vec()), (s(&["p2", "p1"]), b"view two".to_vec())];
        for envelopes in [fixture(), no_broadcast] {
            let b = batch_of(&m, &envelopes);
            for key in ["p1", "p2", "p3", "p4"] {
                assert_eq!(merged(&b, &m, key), addressed_to(&envelopes, key), "{key}");
            }
        }
    }

    /// Its own shape: the mediator's verdict batch, one verdict per participant and then the
    /// settlement notice. The sequencer delivers each participant its verdict before the notice.
    #[test]
    fn a_verdict_precedes_the_notice_that_follows_it() {
        let m = Members::new(["p1", "p2"]).unwrap();
        let envelopes = vec![(s(&["p1"]), b"verdict for p1".to_vec()), (s(&["p2"]), b"verdict for p2".to_vec()),
            (s(&[]), b"notice".to_vec())];
        let b = batch_of(&m, &envelopes);
        assert_eq!(merged(&b, &m, "p1"), vec![b"verdict for p1".to_vec(), b"notice".to_vec()]);
    }

    /// Its own lists: no batch can produce this count, so the test builds the delivered lists
    /// directly, as a colluding submitter and relay could.
    #[test]
    fn a_count_beyond_the_broadcasts_is_refused() {
        let own = vec![Delivered { broadcasts_before: 3, recipients: s(&["p1"]), payload: b"x".to_vec() }];
        let broadcasts: Vec<Delivered> = (0..2)
            .map(|i| Delivered { broadcasts_before: i, recipients: vec![], payload: b"b".to_vec() }).collect();
        assert_eq!(interleave(&own, &broadcasts), Err(ProofError::BeyondBroadcasts { count: 3, broadcasts: 2 }));
    }

    /// Its own lists: an own envelope counting every broadcast goes after the last one, and with no
    /// broadcast at all the own envelopes come back unchanged. Both run through the loop after the
    /// broadcasts, which the batches above never reach with a count equal to the broadcast length.
    #[test]
    fn an_envelope_after_the_last_broadcast_is_placed_last() {
        let d = |count: u32, payload: &[u8], recipients: &[&str]| Delivered { broadcasts_before: count,
            recipients: s(recipients), payload: payload.to_vec() };
        let broadcasts = vec![d(0, b"b0", &[]), d(1, b"b1", &[])];
        let own = vec![d(1, b"middle", &["p1"]), d(2, b"last", &["p1"])];
        let order: Vec<Vec<u8>> = interleave(&own, &broadcasts).unwrap().into_iter().map(|e| e.payload).collect();
        assert_eq!(order, vec![b"b0".to_vec(), b"middle".to_vec(), b"b1".to_vec(), b"last".to_vec()]);
        let alone = vec![d(0, b"one", &["p1"]), d(0, b"two", &["p1"])];
        assert_eq!(interleave(&alone, &[]), Ok(alone.clone()));
    }

    /// The leak the salt closes. `p2`'s first sibling is `p3`'s leaf, and `p3` has no envelope in
    /// this batch. Without the salt, `p2` could compute that empty leaf's hash from the public id
    /// alone and learn that `p3` received nothing.
    #[test]
    fn an_empty_leaf_cannot_be_recognised_without_its_salt() {
        let m = Members::new(["p1", "p2", "p3"]).unwrap();
        let b = batch_of(&m, &[(s(&["p1", "p2"]), b"x".to_vec())]);
        let p = proof(&b, "p2");
        let guessed = leaf_hash("p3", &[0u8; 32], &[]);
        assert_ne!(p.siblings[0], guessed);
    }
}
