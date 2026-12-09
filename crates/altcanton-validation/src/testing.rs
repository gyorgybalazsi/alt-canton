//! Deterministic member keys, for tests in other crates (piece 5-2). Behind the
//! `testing` feature, because a key derived from a public name signs for
//! whoever knows the name.
//!
//! Every request and response is signed by its sender's member key and checked
//! against the topology, so a test topology needs keyed members, and a test
//! needs the private half of each.

use altcanton_model::Topology;
use crate::signature::SigningKey;
use sha2::{Digest, Sha256};

/// `id`'s member key: the same for the same id, in every test and every crate.
pub fn member_key(id: &str) -> SigningKey {
    let mut h = Sha256::new();
    h.update(b"altcanton-testing-member-key");
    h.update(id.as_bytes());
    SigningKey::from_bytes(&h.finalize().into())
}

/// `id`'s ML-DSA-65 member key (#285, stage B): derived as [`member_key`] is, under
/// another label, and signing deterministically so a test's bytes are stable.
pub fn ml_dsa_member_key(id: &str) -> SigningKey {
    let mut h = Sha256::new();
    h.update(b"altcanton-testing-ml-dsa-65-member-key");
    h.update(id.as_bytes());
    SigningKey::ml_dsa_65_deterministic(&h.finalize().into())
}

/// `topology` with every member keyed by [`member_key`].
pub fn keyed(topology: Topology) -> Topology {
    topology.with_member_keys(|id| crate::signature::public_key(&member_key(id)))
}

/// `tree`, signed by `sender`'s [`member_key`] for `domain`.
pub fn signed_tree(mut tree: crate::InformeeTree, sender: &str, domain: &altcanton_model::DomainId)
    -> crate::InformeeTree
{
    use crate::signature::{request_hash, sign};
    tree.request_signature = sign(&member_key(sender), &request_hash(domain, &tree.root_hash));
    tree
}

/// `envelope`, signed by `sender`'s [`member_key`] for `domain`.
pub fn signed_envelope(mut envelope: crate::ViewEnvelope, sender: &str,
    domain: &altcanton_model::DomainId) -> crate::ViewEnvelope
{
    use crate::signature::{request_hash, sign};
    envelope.request_signature = sign(&member_key(sender), &request_hash(domain, &envelope.root_hash));
    envelope
}

/// `response`, signed by its sender's [`member_key`] for `domain`.
pub fn signed_response(mut response: crate::ConfirmationResponse, domain: &altcanton_model::DomainId)
    -> crate::ConfirmationResponse
{
    crate::signature::sign_response(&member_key(&response.sender), domain, &mut response);
    response
}

/// The mediator's key in a test: its topology key, by K11.
pub fn topology_key() -> SigningKey { member_key("topology") }

/// [`topology_key`]'s public half, which a participant checks verdicts against.
pub fn topology_public() -> altcanton_model::PublicKey { crate::signature::public_key(&topology_key()) }

/// `id`'s [`member_key`], shared, as a participant's route holds it.
pub fn signer(id: &str) -> std::sync::Arc<SigningKey> { std::sync::Arc::new(member_key(id)) }

/// `c` under the id its own salt, creation time and fields derive (the ledger time
/// design, L4), so a recipient's input check accepts it. A test that names a contract
/// by hand starts from this rather than from a made-up id.
pub fn authentic(mut c: crate::InputContract) -> crate::InputContract {
    c.contract_id = c.derived_id();
    c
}
