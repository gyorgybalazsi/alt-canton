use altcanton_proto::{SequencedMessage, SubmitRequest};

#[test]
fn generated_types_have_expected_fields() {
    let req = SubmitRequest { sender: "p1".into(), payload: vec![1, 2, 3] };
    assert_eq!(req.sender, "p1");
    assert_eq!(req.payload, vec![1, 2, 3]);

    let msg = SequencedMessage { sequence: 7, sender: "p1".into(), payload: vec![] };
    assert_eq!(msg.sequence, 7);
    assert_eq!(msg.sender, "p1");
}
