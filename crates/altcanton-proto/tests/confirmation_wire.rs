use altcanton_proto::confirmation_proto as conf;

// The messages exist with §7.2's shape. A field this test names and the proto
// lacks is a compile error, which is the point: §7.2 fixes the field numbers and
// the plan must not quietly drift from them.
#[test]
fn the_confirmation_messages_have_seventy_twos_shape() {
    let step = conf::AncestorStep {
        core_hash: vec![0; 32],
        inputs_hash: vec![1; 32],
        informee_hash: vec![2; 32],
        anchors_hash: vec![3; 32],
        subview_hashes: vec![vec![4; 32]],
    };
    assert_eq!(step.subview_hashes.len(), 1);

    let informee = conf::Informee { party: "alice".into(), confirming: true };
    assert!(informee.confirming);

    let reason = conf::RejectReason { code: "conflict".into(), detail: "locked".into() };
    assert_eq!(reason.code, "conflict");

    let counted = conf::CountedResponse {
        view_hash: vec![5; 32],
        party: "bob".into(),
        approve: false,
    };
    assert!(!counted.approve);
}
