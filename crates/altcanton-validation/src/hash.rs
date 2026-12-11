//! §6.6's field-wise view hash.
//!
//! The view hashes four field hashes rather than four fields. Each field hash
//! is a leaf that a holder computes and a non-holder receives whole, so any
//! party recomputes `view_hash` while reading only the fields it is entitled
//! to. The mediator uses that: it holds three opaque field hashes and the
//! informee data in the clear.
//!
//! Each field takes its own domain separator. Without one, a core and an input
//! list that serialise alike would hash alike, and a submitter could move bytes
//! between fields while keeping the view hash.

use crate::view::{Anchor, CoreAction, CoreKind, Informee, InputContract, Role, Subview, View};
use altcanton_model::canon::{put_bool, put_bytes, put_code_ref, put_field_map, put_i64, put_package, put_parties,
    put_salt, put_seed, put_str, put_u32};
use altcanton_model::transaction::InterfaceRef;
use altcanton_model::PartyId;
use sha2::{Digest, Sha256};
use std::fmt;

// v2 since #264's I-1: an exercise's and a fetch's core encoding covers the interface it
// reached its target through, and the interface build that ran.
const CORE_DS: &[u8] = b"altcanton-view-core-v2";
const INPUTS_DS: &[u8] = b"altcanton-view-inputs-v1";
const INFORMEES_DS: &[u8] = b"altcanton-view-informees-v1";
const ANCHORS_DS: &[u8] = b"altcanton-view-anchors-v1";
const VIEW_DS: &[u8] = b"altcanton-view-v1";
const SUBMITTERS_DS: &[u8] = b"altcanton-submitters-v1";
// v2 since the ledger time design (L2): a transaction's root hash covers its ledger time.
const ROOT_DS: &[u8] = b"altcanton-root-v2";
// A reassignment's root hash, which carries no ledger time (the ledger time design, L2). It
// was `ROOT_DS` v1's body until transactions moved to v2.
const REASSIGN_ROOT_DS: &[u8] = b"altcanton-reassign-root-v1";
// The batch commitment's three, which `batch.rs` uses. They live here beside the other seven so
// that one test checks all nineteen against each other.
pub(crate) const BATCH_LEAF_DS: &[u8] = b"altcanton-batch-leaf-v1";
pub(crate) const BATCH_NODE_DS: &[u8] = b"altcanton-batch-node-v1";
pub(crate) const BATCH_DS: &[u8] = b"altcanton-batch-v1";
// Piece 2c's two, which `reassignment.rs` uses: a reassignment view's core, and the
// reassignment id.
pub(crate) const REASSIGN_CORE_DS: &[u8] = b"altcanton-reassign-core-v1";
pub(crate) const REASSIGNMENT_ID_DS: &[u8] = b"altcanton-reassignment-id-v1";
// Piece 3's one, which `topology.rs` uses: the hash a domain's topology key signs.
pub(crate) const TOPOLOGY_DS: &[u8] = b"altcanton-topology-tx-v2";
// Piece 4's one, which `nullifier.rs` uses: the value a request declares per contract it consumes.
pub(crate) const NULLIFIER_DS: &[u8] = b"altcanton-nullifier-v1";
// Piece 5-2's three, which `signature.rs` uses (K9): what a submitting participant signs, what a
// confirming participant signs, and what the mediator signs on a verdict or a settlement notice.
pub(crate) const REQUEST_SIG_DS: &[u8] = b"altcanton-request-sig-v1";
pub(crate) const RESPONSE_SIG_DS: &[u8] = b"altcanton-response-sig-v1";
pub(crate) const VERDICT_SIG_DS: &[u8] = b"altcanton-verdict-sig-v1";
pub(crate) const PARTY_SIG_DS: &[u8] = b"altcanton-party-sig-v1";
// Issue #387: what a member signs to authenticate to a sequencer.
pub(crate) const MEMBER_AUTH_DS: &[u8] = b"altcanton-member-auth-v1";
// The ACS commitments design: H1's element, under which BLAKE3's XOF expands
// one element to its lattice-hash lanes; H5's wire digest of a lattice hash;
// and the signature over a commitment.
pub(crate) const ACS_ELEMENT_DS: &[u8] = b"altcanton-acs-element-v1";
pub(crate) const ACS_DIGEST_DS: &[u8] = b"altcanton-acs-digest-v1";
pub(crate) const ACS_COMMITMENT_SIG_DS: &[u8] = b"altcanton-acs-commitment-sig-v1";

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Hash(pub [u8; 32]);

/// Hex, for events and messages. One-way: nothing parses it back, the way
/// `CodeRef`'s `Display` is one-way.
impl fmt::Display for Hash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for b in self.0 { write!(f, "{b:02x}")?; }
        Ok(())
    }
}

/// The one place a domain separator meets a body. Every hash below goes through
/// it, so no field can be hashed without one.
///
/// **A separator is written without a length prefix**, so `DS ‖ body` names one
/// domain only while no separator is a prefix of another. The bodies are
/// attacker-influenced and the separators are not, so the constants above are
/// the whole guarantee. `no_domain_separator_is_a_prefix_of_another` is what
/// checks them.
pub(crate) fn hash_with(ds: &[u8], body: &[u8]) -> Hash {
    let mut h = Sha256::new();
    h.update(ds);
    h.update(body);
    Hash(h.finalize().into())
}

/// A view's four field hashes. A recipient computes all four. A spine step
/// carries all four, which is what lets a recipient recompute an ancestor's
/// view hash without its content.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FieldHashes {
    pub core: Hash,
    pub inputs: Hash,
    pub informees: Hash,
    pub anchors: Hash,
}

/// An action's interface (#264, I6): a presence flag, then the interface's code ref and the
/// build of its module that ran. Both are hashed, so a dropped or altered interface, or a
/// swapped build, changes the core hash and fails conformance.
fn put_interface(out: &mut Vec<u8>, i: &Option<InterfaceRef>) {
    match i {
        None => put_bool(out, false),
        Some(i) => { put_bool(out, true); put_code_ref(out, &i.code_ref); put_package(out, &i.package); }
    }
}

fn put_anchor(out: &mut Vec<u8>, a: &Anchor) {
    put_u32(out, a.core_index as u32);
    put_u32(out, a.position);
}

/// One core action: its seed, its parent anchor, and its kind. §6.6 names the
/// seed and the anchor explicitly, because §6.1's fold takes the core's own
/// tree shape away and the anchors are what carry it back.
fn put_core_action(out: &mut Vec<u8>, a: &CoreAction) {
    put_seed(out, &a.node_seed);
    match &a.parent {
        None => put_bool(out, false),
        Some(anchor) => { put_bool(out, true); put_anchor(out, anchor); }
    }
    match &a.kind {
        CoreKind::Create(c) => {
            out.push(0x01);
            put_str(out, &c.contract_id.0);
            put_salt(out, &c.salt);
            put_i64(out, c.created_at);
            put_package(out, &c.package);
            put_code_ref(out, &c.code_ref);
            put_parties(out, &c.signatories);
            put_parties(out, &c.observers);
            put_field_map(out, &c.arguments);
        }
        CoreKind::Exercise(ex) => {
            out.push(0x02);
            put_str(out, &ex.target.0);
            put_str(out, &ex.choice);
            put_parties(out, &ex.actors);
            put_parties(out, &ex.choice_observers);
            put_field_map(out, &ex.argument);
            put_bool(out, ex.consuming);
            put_interface(out, &ex.interface);
        }
        CoreKind::Fetch(f) => {
            out.push(0x03);
            put_str(out, &f.target.0);
            put_parties(out, &f.actors);
            put_interface(out, &f.interface);
        }
    }
}

fn core_hash(core: &[CoreAction]) -> Hash {
    let mut out = Vec::new();
    put_u32(&mut out, core.len() as u32);
    for a in core { put_core_action(&mut out, a); }
    hash_with(CORE_DS, &out)
}

/// Sorted by contract id, because a view's inputs are a set. `decompose` already
/// yields them in that order, out of a `BTreeMap`. Sorting here makes the hash a
/// property of the set rather than of one construction path.
pub(crate) fn inputs_hash(inputs: &[InputContract]) -> Hash {
    let mut sorted: Vec<&InputContract> = inputs.iter().collect();
    sorted.sort_by(|a, b| a.contract_id.0.cmp(&b.contract_id.0));
    let mut out = Vec::new();
    put_u32(&mut out, sorted.len() as u32);
    for c in sorted {
        put_str(&mut out, &c.contract_id.0);
        put_salt(&mut out, &c.salt);
        put_i64(&mut out, c.created_at);
        put_package(&mut out, &c.package);
        put_code_ref(&mut out, &c.code_ref);
        put_parties(&mut out, &c.signatories);
        put_parties(&mut out, &c.observers);
        put_field_map(&mut out, &c.arguments);
    }
    hash_with(INPUTS_DS, &out)
}

/// The informees with their roles, and the threshold. §7.2's `AncestorStep`
/// carries this one hash and no threshold field, because the threshold is
/// inside it.
///
/// Sorted by party, because an informee list is a set. §18's third accept rests
/// on this hash: it is what stops a submitter declaring one confirming set to
/// the mediator and another to the recipients.
pub fn informee_hash(informees: &[Informee], threshold: usize) -> Hash {
    let mut sorted: Vec<&Informee> = informees.iter().collect();
    sorted.sort_by(|a, b| a.party.0.cmp(&b.party.0));
    let mut out = Vec::new();
    put_u32(&mut out, sorted.len() as u32);
    for i in sorted {
        put_str(&mut out, &i.party.0);
        out.push(match i.role { Role::Confirming => 0x01, Role::Plain => 0x02 });
    }
    put_u32(&mut out, threshold as u32);
    hash_with(INFORMEES_DS, &out)
}

/// The subview anchors, in subview order and not sorted. `subview_hashes` is a
/// positional list, so the two must line up entry by entry.
pub(crate) fn anchors_hash(subviews: &[Subview]) -> Hash {
    let mut out = Vec::new();
    put_u32(&mut out, subviews.len() as u32);
    for s in subviews { put_anchor(&mut out, &s.anchor); }
    hash_with(ANCHORS_DS, &out)
}

pub fn field_hashes(v: &View) -> FieldHashes {
    FieldHashes {
        core: core_hash(&v.core),
        inputs: inputs_hash(&v.inputs),
        informees: informee_hash(&v.informees, v.threshold),
        anchors: anchors_hash(&v.subviews),
    }
}

pub fn subview_hashes(v: &View) -> Vec<Hash> {
    v.subviews.iter().map(|s| view_hash(&s.view)).collect()
}

/// The view hash from its six parts. A holder passes hashes it computed and the
/// mediator passes three it received, and both get the same answer. That single
/// property is what §6.6 exists for.
pub fn view_hash_from_parts(f: &FieldHashes, subview_hashes: &[Hash]) -> Hash {
    let mut out = Vec::new();
    put_bytes(&mut out, &f.core.0);
    put_bytes(&mut out, &f.inputs.0);
    put_bytes(&mut out, &f.informees.0);
    put_bytes(&mut out, &f.anchors.0);
    put_u32(&mut out, subview_hashes.len() as u32);
    for h in subview_hashes { put_bytes(&mut out, &h.0); }
    hash_with(VIEW_DS, &out)
}

/// The hash covers the subview hashes, so the tree is a Merkle tree and nobody
/// grafts a subview onto a different parent.
pub fn view_hash(v: &View) -> Hash {
    view_hash_from_parts(&field_hashes(v), &subview_hashes(v))
}

pub fn submitters_hash(submitters: &[PartyId]) -> Hash {
    let mut out = Vec::new();
    put_parties(&mut out, submitters);
    hash_with(SUBMITTERS_DS, &out)
}

/// The submitters' hash, then the root view hashes in the roots' own order.
fn root_body(root_view_hashes: &[Hash], submitters_hash: Hash) -> Vec<u8> {
    let mut out = Vec::new();
    put_bytes(&mut out, &submitters_hash.0);
    // Accept: each entry is fixed-width (a length-prefixed 32-byte hash), so
    // the list already self-delimits without this count. Kept anyway as
    // defence against that ever ceasing to be so — the same disposition
    // `put_field_map` gives its own outer prefix.
    put_u32(&mut out, root_view_hashes.len() as u32);
    for h in root_view_hashes { put_bytes(&mut out, &h.0); }
    out
}

/// The transaction's global identity (§6.6): the submitters, then the root view
/// hashes in the roots' own order, then the ledger time (the ledger time design,
/// L2) as a fixed eight-byte big-endian `i64`, microseconds since the epoch.
/// Covering the time is what makes every recipient re-run the contract at the
/// one time the submitter chose.
///
/// This form takes the submitters already hashed, because the mediator holds
/// only the hash. §4's fourth rule keeps a submitter's name away from it, and
/// this is the same field-wise trick §6.6 plays for a view.
pub fn root_hash_from_parts(root_view_hashes: &[Hash], submitters_hash: Hash, ledger_time: i64) -> Hash {
    let mut out = root_body(root_view_hashes, submitters_hash);
    out.extend_from_slice(&ledger_time.to_be_bytes());
    hash_with(ROOT_DS, &out)
}

/// The same hash, for a holder that has the submitters themselves. A recipient
/// recomputes it from the fields its envelope carries, so a submitter cannot
/// tell two recipients different submitter lists or different times.
pub fn root_hash(root_view_hashes: &[Hash], submitters: &[PartyId], ledger_time: i64) -> Hash {
    root_hash_from_parts(root_view_hashes, submitters_hash(submitters), ledger_time)
}

/// A reassignment's root hash: a transaction's body with no ledger time, under
/// its own separator (the ledger time design, L2). A reassignment runs no
/// contract, and Canton's unassignment carries no ledger time either.
pub fn reassignment_root_hash_from_parts(root_view_hashes: &[Hash], submitters_hash: Hash) -> Hash {
    hash_with(REASSIGN_ROOT_DS, &root_body(root_view_hashes, submitters_hash))
}

/// [`reassignment_root_hash_from_parts`], for a holder of the submitters.
pub fn reassignment_root_hash(root_view_hashes: &[Hash], submitters: &[PartyId]) -> Hash {
    reassignment_root_hash_from_parts(root_view_hashes, submitters_hash(submitters))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ledger time for the root hash tests that do not vary it.
    const T: i64 = 1_764_000_000_000_000;
    use altcanton_model::fm;
    use altcanton_model::transaction::{Create, Fetch};
    use altcanton_model::{CodeRef, ContractId, NonEmpty, Seed};
    use crate::view::CoreExercise;

    fn p(s: &str) -> PartyId { PartyId(s.into()) }
    fn seed(b: u8) -> Seed { Seed([b; 32]) }

    fn create(id: &str) -> CoreKind {
        CoreKind::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId(id.into()),
            code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(p("alice")),
            observers: vec![],
            arguments: fm!{"n" => 1i64},
        })
    }

    fn exercise(target: &str) -> CoreKind {
        CoreKind::Exercise(CoreExercise {
            target: ContractId(target.into()),
            choice: "Do".into(),
            actors: NonEmpty::one(p("alice")),
            choice_observers: vec![],
            argument: fm!{},
            consuming: false,
            interface: None,
        })
    }

    /// One exercise, a folded create under it, and one subview beside that
    /// create. The same shape `view.rs`'s tests use, so a reader comparing the
    /// two files compares like with like.
    fn two_children() -> View {
        View {
            core: vec![
                CoreAction { node_seed: seed(1), parent: None, kind: exercise("t") },
                CoreAction { node_seed: seed(2),
                    parent: Some(Anchor { core_index: 0, position: 0 }), kind: create("c0") },
            ],
            inputs: vec![],
            informees: vec![Informee { party: p("alice"), role: Role::Confirming }],
            threshold: 1,
            subviews: vec![Subview {
                anchor: Anchor { core_index: 0, position: 1 },
                view: View {
                    core: vec![CoreAction { node_seed: seed(3), parent: None, kind: create("c1") }],
                    inputs: vec![],
                    informees: vec![Informee { party: p("bob"), role: Role::Confirming }],
                    threshold: 1,
                    subviews: vec![],
                },
            }],
        }
    }

    /// §16's domain-separation test. Constructing a core and an input list whose
    /// canonical bytes are literally equal is not possible here — the two writers
    /// emit different shapes. So the test asserts the property directly, on one
    /// body under all four separators. If the separators were absent or shared,
    /// equal bytes in two fields would produce equal field hashes, and a
    /// submitter could move bytes between fields while keeping the view hash.
    #[test]
    fn the_four_field_separators_hash_one_body_four_different_ways() {
        let body = b"same bytes in every field";
        let all = [
            hash_with(CORE_DS, body),
            hash_with(INPUTS_DS, body),
            hash_with(INFORMEES_DS, body),
            hash_with(ANCHORS_DS, body),
        ];
        for i in 0..all.len() {
            for j in (i + 1)..all.len() {
                assert_ne!(all[i], all[j], "separators {i} and {j} collide");
            }
        }
    }

    /// Distinct separators are not enough. `hash_with` concatenates the
    /// separator and the body with no framing between them, so if one separator
    /// were a prefix of another, an attacker choosing the body could make two
    /// domains hash the same bytes. The test above cannot see that, because it
    /// hashes one fixed body under each separator.
    #[test]
    fn no_domain_separator_is_a_prefix_of_another() {
        let all = [("core", CORE_DS), ("inputs", INPUTS_DS), ("informees", INFORMEES_DS),
            ("anchors", ANCHORS_DS), ("view", VIEW_DS), ("submitters", SUBMITTERS_DS),
            ("root", ROOT_DS), ("reassign-root", REASSIGN_ROOT_DS), ("batch-leaf", BATCH_LEAF_DS), ("batch-node", BATCH_NODE_DS),
            ("batch", BATCH_DS), ("reassign-core", REASSIGN_CORE_DS),
            ("reassignment-id", REASSIGNMENT_ID_DS), ("topology-tx", TOPOLOGY_DS),
            ("nullifier", NULLIFIER_DS), ("request-sig", REQUEST_SIG_DS),
            ("response-sig", RESPONSE_SIG_DS), ("verdict-sig", VERDICT_SIG_DS),
            ("party-sig", PARTY_SIG_DS), ("member-auth", MEMBER_AUTH_DS), ("acs-element", ACS_ELEMENT_DS),
            ("acs-digest", ACS_DIGEST_DS), ("acs-commitment-sig", ACS_COMMITMENT_SIG_DS),
            ("fingerprint", altcanton_model::ids::FINGERPRINT_DS),
            ("tx-seed", altcanton_model::ids::TX_SEED_DS), ("cid", altcanton_model::ids::CID_DS),
            ("node-seed", altcanton_model::ids::SEED_DS), ("salt", altcanton_model::ids::SALT_DS),
            ("source-bundle", altcanton_model::ids::SOURCE_DS)];
        for (i, (na, a)) in all.iter().enumerate() {
            for (j, (nb, b)) in all.iter().enumerate() {
                if i != j {
                    assert!(!b.starts_with(a), "separator {na} is a prefix of separator {nb}");
                }
            }
        }
    }

    /// The view, submitter and root separators must differ from the four field
    /// ones too, or a field hash could stand in for a view hash.
    #[test]
    fn the_view_submitter_and_root_separators_differ_from_the_field_ones() {
        let body = b"same bytes";
        let all = [
            hash_with(CORE_DS, body), hash_with(INPUTS_DS, body),
            hash_with(INFORMEES_DS, body), hash_with(ANCHORS_DS, body),
            hash_with(VIEW_DS, body), hash_with(SUBMITTERS_DS, body),
            hash_with(ROOT_DS, body), hash_with(REASSIGN_ROOT_DS, body),
        ];
        for i in 0..all.len() {
            for j in (i + 1)..all.len() {
                assert_ne!(all[i], all[j], "separators {i} and {j} collide");
            }
        }
    }

    /// §16: a view hash that changes when the informee set changes. This is what
    /// pins §18's third accept.
    #[test]
    fn changing_an_informees_role_moves_the_view_hash() {
        let before = two_children();
        let mut after = two_children();
        after.informees[0].role = Role::Plain;
        assert_ne!(view_hash(&before), view_hash(&after));
    }

    #[test]
    fn adding_an_informee_moves_the_view_hash() {
        let before = two_children();
        let mut after = two_children();
        after.informees.push(Informee { party: p("carol"), role: Role::Plain });
        assert_ne!(view_hash(&before), view_hash(&after));
    }

    #[test]
    fn changing_the_threshold_moves_the_view_hash() {
        let before = two_children();
        let mut after = two_children();
        after.threshold = 2;
        assert_ne!(view_hash(&before), view_hash(&after));
    }

    /// The informee list is a set, so its order is not part of the view.
    #[test]
    fn reordering_the_informees_leaves_the_view_hash_alone() {
        let mut before = two_children();
        before.informees = vec![
            Informee { party: p("alice"), role: Role::Confirming },
            Informee { party: p("bob"), role: Role::Plain },
        ];
        let mut after = two_children();
        after.informees = vec![
            Informee { party: p("bob"), role: Role::Plain },
            Informee { party: p("alice"), role: Role::Confirming },
        ];
        assert_eq!(view_hash(&before), view_hash(&after));
    }

    /// The tree is a Merkle tree: a subview moved to another parent's position
    /// changes the hash, because the anchors are hashed beside the subview
    /// hashes.
    #[test]
    fn moving_a_subview_to_another_position_moves_the_view_hash() {
        let mut before = two_children();
        // A second position under the same core action. This test hashes and
        // never reassembles, so the positions need not fill 0..n.
        before.core[1].parent = Some(Anchor { core_index: 0, position: 2 });
        let mut after = before.clone();
        after.subviews[0].anchor.position = 3;
        assert_ne!(view_hash(&before), view_hash(&after));
    }

    #[test]
    fn a_views_own_subview_hash_is_that_subviews_view_hash() {
        let v = two_children();
        assert_eq!(subview_hashes(&v), vec![view_hash(&v.subviews[0].view)]);
    }

    /// Editing a subview's content moves the parent's hash, which is what makes
    /// the parent commit to its children.
    #[test]
    fn editing_a_subview_moves_the_parents_view_hash() {
        let before = two_children();
        let mut after = two_children();
        after.subviews[0].view.core[0].node_seed = seed(9);
        assert_ne!(view_hash(&before), view_hash(&after));
    }

    #[test]
    fn changing_a_core_actions_node_seed_moves_the_view_hash() {
        let before = two_children();
        let mut after = two_children();
        after.core[1].node_seed = seed(9);
        assert_ne!(view_hash(&before), view_hash(&after));
    }

    /// §6.3's eighth item is inside the hash, so a wrong parent anchor is not
    /// only detectable by reassembly but also bound to the view's identity.
    #[test]
    fn changing_a_core_actions_parent_anchor_moves_the_view_hash() {
        let before = two_children();
        let mut after = two_children();
        after.core[1].parent = Some(Anchor { core_index: 0, position: 5 });
        assert_ne!(view_hash(&before), view_hash(&after));
    }

    #[test]
    fn a_core_action_that_loses_its_parent_anchor_moves_the_view_hash() {
        let before = two_children();
        let mut after = two_children();
        after.core[1].parent = None;
        assert_ne!(view_hash(&before), view_hash(&after));
    }

    #[test]
    fn changing_a_fetch_target_moves_the_view_hash() {
        let mut before = two_children();
        before.core[1].kind = CoreKind::Fetch(Fetch {
            target: ContractId("t".into()), actors: NonEmpty::one(p("alice")), interface: None });
        let mut after = before.clone();
        after.core[1].kind = CoreKind::Fetch(Fetch {
            target: ContractId("u".into()), actors: NonEmpty::one(p("alice")), interface: None });
        assert_ne!(view_hash(&before), view_hash(&after));
    }

    fn input(id: &str) -> InputContract {
        InputContract { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
            contract_id: ContractId(id.into()), code_ref: CodeRef::new("m", "T"),
            signatories: vec![p("alice")], observers: vec![], arguments: fm!{"n" => 1i64},
        }
    }

    #[test]
    fn reordering_the_inputs_leaves_the_view_hash_alone() {
        let mut before = two_children();
        before.inputs = vec![input("a"), input("b")];
        let mut after = two_children();
        after.inputs = vec![input("b"), input("a")];
        assert_eq!(view_hash(&before), view_hash(&after));
    }

    /// A view names the build each input was created under, so a recipient that
    /// holds another build of the template sees a different view.
    #[test]
    fn changing_an_inputs_package_moves_the_view_hash() {
        let mut before = two_children();
        before.inputs = vec![input("a")];
        let mut after = two_children();
        let mut edited = input("a");
        edited.package = altcanton_model::PackageId([8; 32]);
        after.inputs = vec![edited];
        assert_ne!(view_hash(&before), view_hash(&after));
    }

    #[test]
    fn changing_a_creates_package_moves_the_view_hash() {
        let before = two_children();
        let mut after = two_children();
        let CoreKind::Create(c) = &mut after.core[1].kind else { panic!("core 1 is a create") };
        c.package = altcanton_model::PackageId([8; 32]);
        assert_ne!(view_hash(&before), view_hash(&after));
    }

    #[test]
    fn changing_an_inputs_arguments_moves_the_view_hash() {
        let mut before = two_children();
        before.inputs = vec![input("a")];
        let mut after = two_children();
        let mut edited = input("a");
        edited.arguments = fm!{"n" => 2i64};
        after.inputs = vec![edited];
        assert_ne!(view_hash(&before), view_hash(&after));
    }

    /// §6.6, as the pilot settled it on 2026-08-30: the root hash covers the
    /// submitters, so a recipient that recomputes it detects a lie about them.
    #[test]
    fn the_root_hash_covers_the_submitters() {
        let tops = vec![view_hash(&two_children())];
        assert_ne!(root_hash(&tops, &[p("alice")], T), root_hash(&tops, &[p("bob")], T));
    }

    /// `root_hash` takes `&[Hash]`, so nothing about a view is relevant to what
    /// it does. Deriving the two hashes from views would borrow whichever field
    /// made them differ, coupling this test to that field's own test — this
    /// test does not care how a view hashes, only that `root_hash` orders.
    #[test]
    fn the_root_hash_covers_the_order_of_the_root_views() {
        let a = Hash([1u8; 32]);
        let b = Hash([2u8; 32]);
        let subs = [p("alice")];
        assert_ne!(root_hash(&[a, b], &subs, T), root_hash(&[b, a], &subs, T));
    }

    #[test]
    fn the_root_hash_covers_how_many_root_views_there_are() {
        let a = view_hash(&two_children());
        assert_ne!(root_hash(&[a], &[p("alice")], T), root_hash(&[a, a], &[p("alice")], T));
    }

    /// The mediator computes the root hash from a submitters hash it received,
    /// and a holder computes it from the submitters. **The two forms must
    /// agree**, or the mediator rejects every tree an honest submitter sends.
    #[test]
    fn the_two_root_hash_forms_agree() {
        let tops = vec![view_hash(&two_children())];
        let subs = [p("alice"), p("bob")];
        assert_eq!(root_hash(&tops, &subs, T),
                   root_hash_from_parts(&tops, submitters_hash(&subs), T));
    }

    /// The submitters are a set, like every other party list in this file.
    #[test]
    fn reordering_the_submitters_leaves_the_root_hash_alone() {
        let tops = vec![view_hash(&two_children())];
        assert_eq!(root_hash(&tops, &[p("alice"), p("bob")], T),
                   root_hash(&tops, &[p("bob"), p("alice")], T));
    }

    /// The ledger time design, L2: the root hash covers the ledger time, to the
    /// microsecond, so a recipient re-runs the contract at the time the
    /// submitter chose and no other.
    #[test]
    fn the_root_hash_covers_the_ledger_time() {
        let tops = vec![view_hash(&two_children())];
        assert_ne!(root_hash(&tops, &[p("alice")], T), root_hash(&tops, &[p("alice")], T + 1));
        assert_ne!(root_hash(&tops, &[p("alice")], 0), root_hash(&tops, &[p("alice")], -1));
    }

    /// A reassignment's root hash is not a transaction's at any time, and the
    /// two forms of each agree.
    #[test]
    fn a_reassignment_root_hash_is_not_a_transaction_root_hash() {
        let tops = vec![view_hash(&two_children())];
        let subs = [p("alice")];
        let r = reassignment_root_hash(&tops, &subs);
        assert_eq!(r, reassignment_root_hash_from_parts(&tops, submitters_hash(&subs)));
        for t in [0, T, i64::MIN, i64::MAX] { assert_ne!(r, root_hash(&tops, &subs, t)); }
    }

    /// A known answer for the core hash (#264 I-1). It pins the separator, `altcanton-view-core-v2`,
    /// and where an exercise's and a fetch's interface sit in the encoding, which no hash-moves
    /// test can: putting `CORE_DS` back to v1 moves every hash alike and leaves those green.
    /// A deliberate change to the core encoding changes this value with a new separator.
    #[test]
    fn the_core_hash_of_a_fixed_core_is_known() {
        use altcanton_model::transaction::InterfaceRef;
        let iface = |name: &str, b: u8| Some(InterfaceRef { code_ref: CodeRef::new("asset", name),
            package: altcanton_model::PackageId([b; 32]) });
        let mut ex = exercise("t");
        if let CoreKind::Exercise(e) = &mut ex { e.interface = iface("Asset", 9); }
        let core = vec![
            CoreAction { node_seed: seed(1), parent: None, kind: ex },
            CoreAction { node_seed: seed(2), parent: Some(Anchor { core_index: 0, position: 0 }),
                kind: CoreKind::Fetch(Fetch { target: ContractId("t".into()), actors: NonEmpty::one(p("alice")),
                    interface: iface("Holding", 10) }) },
            CoreAction { node_seed: seed(3), parent: Some(Anchor { core_index: 0, position: 1 }), kind: exercise("u") },
        ];
        assert_eq!(core_hash(&core).to_string(), "6833ff49a8d97ed9771435774b0693627e45c0b5f69630008ef25d8e5678b59e");
    }
}
