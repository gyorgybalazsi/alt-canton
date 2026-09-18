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
fn the_receipt_is_root_then_submitter() {
    let key = Keypair::new().pubkey();
    let m = relay::receipt_message(&Hash([4; 32]), &key);
    assert_eq!(&m[..32], &[4; 32]);
    assert_eq!(&m[32..], key.as_ref());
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
