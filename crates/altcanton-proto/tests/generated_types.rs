use altcanton_proto::{Envelope, SequencedMessage, SubmitRequest};

#[test]
fn generated_types_have_expected_fields() {
    let req = SubmitRequest {
        sender: "p1".into(),
        envelopes: vec![Envelope::to(vec!["p2".into()], vec![1, 2, 3])],
        nullifiers: vec![],
        release: None, max_record_time: None
    };
    assert_eq!(req.sender, "p1");
    assert_eq!(req.envelopes[0].recipients, vec!["p2".to_string()]);
    assert_eq!(req.envelopes[0].payload, vec![1, 2, 3]);

    let msg = SequencedMessage { sequence: 7, sender: "p1".into(), envelopes: vec![],
        domain: "domain-a".into(), nullifiers: vec![], release: None, record_time: 0 };
    assert_eq!(msg.sequence, 7);
    assert_eq!(msg.sender, "p1");
    assert!(msg.envelopes.is_empty());
}

// §7.1's one documented special case. 3a's messages are broadcasts, and their
// tests keep their meaning only while an empty recipient list means everyone.
#[test]
fn a_broadcast_envelope_names_no_recipient() {
    let e = Envelope::broadcast(vec![9]);
    assert!(e.recipients.is_empty());
    assert_eq!(e.payload, vec![9]);
}
