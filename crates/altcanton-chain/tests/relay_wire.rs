//! The relay's shared half: the member-key map, the signed messages, and the leaf conversions.

use altcanton_chain::relay::{self, MemberKeys, MemberKeysError, WireError};
use altcanton_proto::relay_proto;
use altcanton_validation::batch::{Delivered, DeliveryProof};
use altcanton_validation::Hash;
use solana_keypair::Keypair;
use solana_signer::Signer;

#[test]
fn the_map_refuses_the_empty_id() {
    assert_eq!(MemberKeys::new([("", Keypair::new().pubkey())]).unwrap_err(), MemberKeysError::EmptyId);
}

#[test]
fn the_map_refuses_an_id_named_twice() {
    let err = MemberKeys::new([("p1", Keypair::new().pubkey()), ("p1", Keypair::new().pubkey())]).unwrap_err();
    assert_eq!(err, MemberKeysError::DuplicateId { id: "p1".into() });
}

#[test]
fn the_map_refuses_one_pair_given_twice_as_a_duplicate_id() {
    let key = Keypair::new().pubkey();
    let err = MemberKeys::new([("p1", key), ("p1", key)]).unwrap_err();
    assert_eq!(err, MemberKeysError::DuplicateId { id: "p1".into() },
        "one id given twice with one key is a duplicate id, not a shared key");
}

/// **A repeated id wins over a shared key wherever both hold.** The map checks the id first, so a
/// misconfiguration that repeats an id and reuses its key is reported as the repeat, which is the
/// fault an operator can act on. Both inputs were refused before the order changed; only the
/// message moved.
#[test]
fn a_repeated_id_is_reported_even_when_it_also_shares_a_key() {
    let (k1, k2) = (Keypair::new().pubkey(), Keypair::new().pubkey());
    let err = MemberKeys::new([("p1", k1), ("p2", k2), ("p1", k2)]).unwrap_err();
    assert_eq!(err, MemberKeysError::DuplicateId { id: "p1".into() });
}

#[test]
fn the_map_refuses_one_key_for_two_ids() {
    let key = Keypair::new().pubkey();
    let err = MemberKeys::new([("p1", key), ("p2", key)]).unwrap_err();
    assert_eq!(err, MemberKeysError::DuplicateKey { key: key.to_string(), first: "p1".into(), second: "p2".into() });
}

#[test]
fn the_map_looks_up_both_ways_and_yields_the_batch_member_list() {
    let (a, b) = (Keypair::new().pubkey(), Keypair::new().pubkey());
    let keys = MemberKeys::new([("p2", b), ("p1", a)]).unwrap();
    assert_eq!(keys.key_of("p1"), Some(&a));
    assert_eq!(keys.id_of(&b), Some("p2"));
    assert_eq!(keys.id_of(&Keypair::new().pubkey()), None);
    let members = keys.members();
    assert_eq!(members.leaf_count(), 3);
    assert_eq!(members.position_of("p1"), Some(1));
    assert_eq!(members.position_of("p2"), Some(2));
}

#[test]
fn neither_signing_prefix_is_a_prefix_of_the_other() {
    assert!(!relay::STORE_DS.starts_with(relay::FETCH_DS));
    assert!(!relay::FETCH_DS.starts_with(relay::STORE_DS));
}

#[test]
fn each_signed_message_starts_with_its_own_prefix() {
    let root = Hash([1; 32]);
    assert_eq!(relay::store_message(&root), [relay::STORE_DS, &root.0[..]].concat());
    assert_eq!(relay::fetch_message(&root, "p1"), [relay::FETCH_DS, &root.0[..], b"p1"].concat());
}

#[test]
fn each_signed_message_is_bound_to_what_it_names() {
    let root = Hash([1; 32]);
    let base = relay::fetch_message(&root, "p1");
    assert_ne!(base, relay::fetch_message(&Hash([2; 32]), "p1"));
    assert_ne!(base, relay::fetch_message(&root, "p2"));
    assert_ne!(relay::store_message(&root), relay::store_message(&Hash([2; 32])));
}

#[test]
fn the_receipt_is_root_then_submitter_then_its_deadline() {
    let key = Keypair::new().pubkey();
    // Every byte of the deadline differs, so a reversed or truncated encoding fails.
    let not_after = 0x0102_0304_0506_0708_i64;
    let m = relay::receipt_message(&Hash([4; 32]), &key, not_after);
    assert_eq!(m.len(), relay::RECEIPT_LEN);
    assert_eq!(&m[..32], &[4; 32]);
    assert_eq!(&m[32..64], key.as_ref());
    assert_eq!(&m[64..], &[8, 7, 6, 5, 4, 3, 2, 1]);
}

#[test]
fn a_leaf_survives_the_wire_with_every_field() {
    let proof = DeliveryProof {
        salt: [7; 32],
        envelopes: vec![
            Delivered { broadcasts_before: 2, recipients: vec!["p2".into(), "p1".into()], payload: b"one".to_vec() },
            Delivered { broadcasts_before: 3, recipients: vec!["p1".into()], payload: b"two".to_vec() },
        ],
        siblings: vec![Hash([8; 32]), Hash([9; 32])],
    };
    assert_eq!(relay::leaf_from_wire(relay::leaf_to_wire(&proof)).unwrap(), proof);
}

#[test]
fn a_short_key_or_signature_does_not_decode() {
    assert_eq!(relay::key_of(&[1; 31]).unwrap_err(), WireError::KeyLength(31));
    assert_eq!(relay::signature_of(&[1; 65]).unwrap_err(), WireError::SignatureLength(65));
    assert_eq!(relay::salt_of(&[1; 33]).unwrap_err(), WireError::SaltLength(33));
    assert_eq!(relay::hash_of(&[1; 31]).unwrap_err(), WireError::HashLength(31));
}

#[test]
fn a_leaf_with_a_short_salt_or_sibling_does_not_decode() {
    let leaf = |salt: Vec<u8>, sibling: Vec<u8>| relay_proto::Leaf { salt, envelopes: vec![], siblings: vec![sibling] };
    assert_eq!(relay::leaf_from_wire(leaf(vec![7; 31], vec![8; 32])).unwrap_err(), WireError::SaltLength(31));
    assert_eq!(relay::leaf_from_wire(leaf(vec![7; 32], vec![8; 33])).unwrap_err(), WireError::HashLength(33));
}

// ---- Piece 3: a member list read off the topology ----

use altcanton_chain::relay::{MemberHistory, MemberView};
use std::sync::{Arc, Mutex};

/// p1 alone before sequence 3, p1 and p2 from it, folded as far as the test says.
struct Staged(Arc<Mutex<Option<u64>>>, MemberKeys, MemberKeys);

impl MemberHistory for Staged {
    fn members_at(&self, seq: u64) -> MemberKeys { if seq < 3 { self.1.clone() } else { self.2.clone() } }
    fn folded(&self) -> Option<u64> { *self.0.lock().unwrap() }
}

fn staged(folded: Option<u64>) -> (MemberView, Arc<Mutex<Option<u64>>>) {
    let p1 = Keypair::new().pubkey();
    let before = MemberKeys::new([("p1", p1)]).unwrap();
    let after = MemberKeys::new([("p1", p1), ("p2", Keypair::new().pubkey())]).unwrap();
    let folded = Arc::new(Mutex::new(folded));
    (MemberView::new(Staged(folded.clone(), before, after)), folded)
}

/// **The state at `s` is final once `s - 1` is folded** (T2): a transaction ordered at `s - 1`
/// takes effect at `s`, and nothing ordered at `s` does. The boundary is tested on both sides.
#[test]
fn the_state_at_a_sequence_is_ready_once_the_one_before_is_folded() {
    let (view, _) = staged(Some(3));
    assert!(view.ready(4), "3 is folded, so the state at 4 is final");
    assert!(!view.ready(5), "4 is not folded, so the state at 5 may still move");
    assert_eq!(view.members_at(4).map(|k| k.ids().count()), Some(2));
    assert!(view.members_at(5).is_none());
}

/// Nothing folded yet: only the genesis state, at 0, is final.
#[test]
fn before_any_fold_only_the_genesis_state_is_ready() {
    let (view, _) = staged(None);
    assert!(view.ready(0));
    assert!(!view.ready(1));
    assert_eq!(view.head().0, 0);
}

/// **A submitter builds over the freshest final state** (T8), the one after the last folded.
#[test]
fn the_head_is_the_sequence_after_the_last_folded() {
    let (view, _) = staged(Some(2));
    let (seq, keys) = view.head();
    assert_eq!(seq, 3);
    assert_eq!(keys.ids().collect::<Vec<_>>(), vec!["p1", "p2"], "the state at 3 holds p2");
}

/// A fixed list reads the same members everywhere, and its head is 0.
#[test]
fn a_fixed_list_is_ready_everywhere_and_heads_at_zero() {
    let keys = MemberKeys::new([("p1", Keypair::new().pubkey())]).unwrap();
    let view = MemberView::fixed(keys.clone());
    assert!(view.ready(u64::MAX));
    assert_eq!(view.head(), (0, keys));
}

/// `wait` returns once the fold catches up, and names the last folded sequence when it does not.
#[tokio::test]
async fn waiting_for_a_state_ends_when_the_fold_reaches_it_or_times_out() {
    let (view, folded) = staged(Some(1));
    let err = view.wait(5, std::time::Duration::from_millis(50)).await.unwrap_err();
    assert!(err.contains("through sequence 4") && err.contains("Some(1)"), "{err}");
    let waiting = tokio::spawn({
        let view = view.clone();
        async move { view.wait(5, std::time::Duration::from_secs(5)).await }
    });
    *folded.lock().unwrap() = Some(4);
    assert_eq!(waiting.await.unwrap().unwrap().ids().count(), 2);
}

/// **A keyless member is left out of the chain's list**: it cannot sign an order.
#[test]
fn a_keyless_member_is_no_chain_member() {
    let keys = MemberKeys::keyed([("p1".to_string(), Some([1; 32])), ("p2".to_string(), None)]);
    assert_eq!(keys.ids().collect::<Vec<_>>(), vec!["p1"]);
}
