use altcanton_model::transaction::{Action, Create, Exercise, Fetch, Transaction};
use altcanton_model::{CodeRef, ContractId, PartyId, Seed};
use altcanton_proto::codec::{decode_bytes, encode_bytes};
use serde_json::json;

#[test]
fn round_trip_nested_args_and_consequences() {
    let t = Transaction {
        seed: Seed([7u8; 32]),
        submitters: vec![PartyId("alice".into())],
        roots: vec![
            Action::Create(Create {
                contract_id: ContractId("c0".into()),
                code_ref: CodeRef("m#T".into()),
                signatories: vec![PartyId("alice".into())],
                observers: vec![PartyId("bob".into())],
                arguments: json!({"amount": 10, "nested": {"flag": true, "tags": ["a","b"]}}),
            }),
            Action::Exercise(Exercise {
                target: ContractId("c0".into()),
                choice: "Transfer".into(),
                actors: vec![PartyId("alice".into())],
                choice_observers: vec![],
                argument: json!({"to": "bob"}),
                consuming: true,
                consequences: vec![Action::Fetch(Fetch {
                    target: ContractId("c1".into()),
                    actors: vec![PartyId("bob".into())],
                })],
            }),
        ],
    };
    let bytes = encode_bytes(&t).unwrap();
    assert_eq!(t, decode_bytes(&bytes).unwrap());
}

#[test]
fn empty_args_round_trip() {
    let t = Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create {
            contract_id: ContractId("c0".into()),
            code_ref: CodeRef("m#T".into()),
            signatories: vec![PartyId("alice".into())],
            observers: vec![],
            arguments: json!({}),
        })],
    };
    assert_eq!(t, decode_bytes(&encode_bytes(&t).unwrap()).unwrap());
}
