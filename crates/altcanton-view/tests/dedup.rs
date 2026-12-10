//! The command deduplication table in a participant's own database.

use altcanton_model::fm;
use altcanton_model::transaction::{Action, Create};
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId};
use altcanton_store::testing::{query, TestServer};
use altcanton_validation::Hash;
use altcanton_view::dedup::{self, Recorded};
use altcanton_view::{apply_views, record_skipped, ApplyOutcome, ParticipantStore};

fn dom() -> altcanton_model::DomainId { altcanton_model::DomainId::default_domain() }

async fn start() -> (TestServer, ParticipantStore) {
    let server = TestServer::start().await;
    let uri = server.database("store").await;
    let store = ParticipantStore::connect("alice-node", &uri).await.unwrap();
    store.bootstrap().await.unwrap();
    (server, store)
}

fn parties(ps: &[&str]) -> Vec<String> { ps.iter().map(|s| s.to_string()).collect() }

fn a_create_action(cid: &str) -> Action {
    Action::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
        contract_id: ContractId(cid.into()),
        code_ref: CodeRef::new("m", "T"),
        signatories: NonEmpty::one(PartyId("alice".into())),
        observers: vec![],
        arguments: fm! {"amount" => 1i64},
    })
}

/// **The acceptance is written with the transaction.** The request this node
/// recorded as pending becomes accepted, linked to its transaction, by the very
/// apply that commits it, and a record under another root hash is untouched.
#[tokio::test]
async fn an_applied_request_marks_its_own_record_accepted() {
    let (_s, store) = start().await;
    let alice = parties(&["alice"]);
    let root = Hash([7u8; 32]);
    dedup::record_pending(&store.inner, "", "c1", &alice, dom().as_str(), &root.0, None, 1).await.unwrap();
    dedup::record_pending(&store.inner, "", "c2", &alice, dom().as_str(), &[8u8; 32], None, 1).await.unwrap();

    let out = apply_views(&store, &dom(), 4, root, altcanton_view::Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64])),
        &[PartyId("alice".into())], vec![a_create_action("x0")], 0, None, None).await.unwrap();
    assert_eq!(out, ApplyOutcome::Applied);

    assert_eq!(dedup::lookup(&store.inner, "", "c1", &alice, 0).await.unwrap(),
        Some(Recorded::Accepted { domain: "default".into(), offset: 4 }));
    let link = query(&store.inner, "RETURN <string> dedup:['', 'c1', ['alice']].transaction").await;
    assert_eq!(link, surrealdb::types::Value::String("transaction:['default', 4]".into()));
    assert_eq!(dedup::lookup(&store.inner, "", "c2", &alice, 0).await.unwrap(), Some(Recorded::Pending));
}

/// A record is refused while it was written after the cutoff, and ignored once
/// it was written at or before it, before any prune. The window runs from the
/// acceptance, not from the `pending` write.
#[tokio::test]
async fn a_record_is_forgotten_once_the_window_passes() {
    let (_s, store) = start().await;
    let alice = parties(&["alice"]);
    dedup::record_pending(&store.inner, "", "c1", &alice, "default", &[1u8; 32], None, 10).await.unwrap();
    dedup::record_accepted(&store.inner, "", "c1", &alice, 3, 1000).await.unwrap();
    assert_eq!(dedup::lookup(&store.inner, "", "c1", &alice, 999).await.unwrap(),
        Some(Recorded::Accepted { domain: "default".into(), offset: 3 }));
    assert_eq!(dedup::lookup(&store.inner, "", "c1", &alice, 1000).await.unwrap(), None);
    // The prune deletes exactly what the lookup ignores.
    dedup::record_pending(&store.inner, "", "c2", &alice, "default", &[2u8; 32], None, 1001).await.unwrap();
    dedup::prune(&store.inner, 1000).await.unwrap();
    let left = query(&store.inner, "RETURN array::len(SELECT VALUE id FROM dedup)").await;
    assert_eq!(left, surrealdb::types::Value::Number(surrealdb::types::Number::Int(1)));
    assert_eq!(dedup::lookup(&store.inner, "", "c2", &alice, 1000).await.unwrap(), Some(Recorded::Pending));
}

/// The same set of parties in another order names one record; another set, another
/// command id, or another user (issue #317's D7), names another.
#[tokio::test]
async fn a_change_is_its_user_its_command_id_and_its_set_of_parties() {
    let (_s, store) = start().await;
    dedup::record_pending(&store.inner, "", "c1", &parties(&["bob", "alice"]), "default", &[1u8; 32], None, 1)
        .await.unwrap();
    assert_eq!(dedup::lookup(&store.inner, "", "c1", &parties(&["alice", "bob"]), 0).await.unwrap(),
        Some(Recorded::Pending));
    assert_eq!(dedup::lookup(&store.inner, "", "c1", &parties(&["alice"]), 0).await.unwrap(), None);
    assert_eq!(dedup::lookup(&store.inner, "", "c2", &parties(&["alice", "bob"]), 0).await.unwrap(), None);
    assert_eq!(dedup::lookup(&store.inner, "u1", "c1", &parties(&["alice", "bob"]), 0).await.unwrap(), None);
    dedup::record_pending(&store.inner, "u1", "c1", &parties(&["alice"]), "default", &[2u8; 32], None, 1)
        .await.unwrap();
    assert_eq!(dedup::lookup(&store.inner, "u1", "c1", &parties(&["alice"]), 0).await.unwrap(),
        Some(Recorded::Pending));
    assert_eq!(dedup::lookup(&store.inner, "u2", "c1", &parties(&["alice"]), 0).await.unwrap(), None);
}

/// A request that may have been ordered stays refused as unknown, with or without
/// its sequence. Neither that nor a rejection undoes an acceptance, and a
/// rejection of a pending request frees the change.
#[tokio::test]
async fn an_unanswered_or_rejected_request_ends_as_its_sequence_says() {
    let (_s, store) = start().await;
    let alice = parties(&["alice"]);
    for id in ["seq", "unseq", "acc", "rej"] {
        dedup::record_pending(&store.inner, "", id, &alice, "default", &[1u8; 32], None, 1).await.unwrap();
    }
    dedup::record_unknown(&store.inner, "", "seq", &alice, Some(7)).await.unwrap();
    dedup::record_unknown(&store.inner, "", "unseq", &alice, None).await.unwrap();
    dedup::record_accepted(&store.inner, "", "acc", &alice, 2, 5).await.unwrap();
    dedup::record_unknown(&store.inner, "", "acc", &alice, Some(9)).await.unwrap();
    dedup::record_rejected(&store.inner, "", "acc", &alice).await.unwrap();
    dedup::record_rejected(&store.inner, "", "rej", &alice).await.unwrap();

    assert_eq!(dedup::lookup(&store.inner, "", "seq", &alice, 0).await.unwrap(),
        Some(Recorded::Unknown { sequence: Some(7) }));
    assert_eq!(dedup::lookup(&store.inner, "", "unseq", &alice, 0).await.unwrap(),
        Some(Recorded::Unknown { sequence: None }));
    assert_eq!(dedup::lookup(&store.inner, "", "acc", &alice, 0).await.unwrap(),
        Some(Recorded::Accepted { domain: "default".into(), offset: 2 }));
    assert_eq!(dedup::lookup(&store.inner, "", "rej", &alice, 0).await.unwrap(), None);
}

/// The watermark's record time, as `lookup` reads it.
async fn watermark_record_time(store: &ParticipantStore) -> surrealdb::types::Value {
    query(&store.inner, "RETURN counter:['applied_seq', 'default'].record_time").await
}

/// The ledger time design, T4b. A request recorded `pending` with a `max_record_time`, and
/// never seen sequenced, is settled once this node has applied a sequence stamped after
/// that maximum, and the change is free. A stamp at the maximum itself settles nothing,
/// since an orderer may still sequence the request at exactly that time.
#[tokio::test]
async fn an_unsequenced_request_is_settled_once_the_domain_passes_its_max_record_time() {
    let (_s, store) = start().await;
    let alice = parties(&["alice"]);
    record_skipped(&store, &dom(), 0, None, Some(500)).await.unwrap();
    dedup::record_pending(&store.inner, "", "c1", &alice, "default", &[1u8; 32], Some(1000), 1).await.unwrap();
    assert_eq!(dedup::lookup(&store.inner, "", "c1", &alice, 0).await.unwrap(), Some(Recorded::Pending));

    record_skipped(&store, &dom(), 1, None, Some(1000)).await.unwrap();
    assert_eq!(dedup::lookup(&store.inner, "", "c1", &alice, 0).await.unwrap(), Some(Recorded::Pending),
        "a sequence stamped at the maximum itself");

    record_skipped(&store, &dom(), 2, None, Some(1001)).await.unwrap();
    assert_eq!(dedup::lookup(&store.inner, "", "c1", &alice, 0).await.unwrap(), None);
    // And the change takes a fresh `pending` record, which nothing has passed.
    dedup::record_pending(&store.inner, "", "c1", &alice, "default", &[2u8; 32], Some(5000), 2).await.unwrap();
    assert_eq!(dedup::lookup(&store.inner, "", "c1", &alice, 0).await.unwrap(), Some(Recorded::Pending));
}

/// A record written before this node applied anything on its domain never settles: a fresh
/// store may start part-way through, so the domain could have sequenced the request before
/// the first sequence this node applies (found by independent review).
#[tokio::test]
async fn a_record_written_before_the_domains_first_apply_never_settles() {
    let (_s, store) = start().await;
    let alice = parties(&["alice"]);
    dedup::record_pending(&store.inner, "", "c1", &alice, "default", &[1u8; 32], Some(1000), 1).await.unwrap();
    record_skipped(&store, &dom(), 5, None, Some(2000)).await.unwrap();
    record_skipped(&store, &dom(), 6, None, Some(3000)).await.unwrap();
    assert_eq!(dedup::lookup(&store.inner, "", "c1", &alice, 0).await.unwrap(), Some(Recorded::Pending));
}

/// A watermark whose record time already passes the maximum when the record is written,
/// as one a renumbered sequencer's sequences never move would keep, settles nothing until
/// the watermark itself moves on.
#[tokio::test]
async fn a_record_settles_only_once_the_watermark_moves_past_it() {
    let (_s, store) = start().await;
    let alice = parties(&["alice"]);
    record_skipped(&store, &dom(), 0, None, Some(5000)).await.unwrap();
    dedup::record_pending(&store.inner, "", "c1", &alice, "default", &[1u8; 32], Some(1000), 1).await.unwrap();
    assert_eq!(dedup::lookup(&store.inner, "", "c1", &alice, 0).await.unwrap(), Some(Recorded::Pending));
    record_skipped(&store, &dom(), 1, None, Some(5001)).await.unwrap();
    assert_eq!(dedup::lookup(&store.inner, "", "c1", &alice, 0).await.unwrap(), None);
}

/// An `unknown` record settles as a `pending` one does when its submitter heard no
/// sequence, and never when it heard one: that request was sequenced, and only its
/// verdict says what became of it.
#[tokio::test]
async fn an_unknown_request_is_settled_only_if_no_sequence_came_back() {
    let (_s, store) = start().await;
    let alice = parties(&["alice"]);
    record_skipped(&store, &dom(), 0, None, Some(500)).await.unwrap();
    for id in ["sequenced", "unsequenced"] {
        dedup::record_pending(&store.inner, "", id, &alice, "default", &[1u8; 32], Some(1000), 1).await.unwrap();
    }
    dedup::record_unknown(&store.inner, "", "sequenced", &alice, Some(1)).await.unwrap();
    dedup::record_unknown(&store.inner, "", "unsequenced", &alice, None).await.unwrap();
    record_skipped(&store, &dom(), 1, None, Some(2000)).await.unwrap();
    assert_eq!(dedup::lookup(&store.inner, "", "sequenced", &alice, 0).await.unwrap(),
        Some(Recorded::Unknown { sequence: Some(1) }));
    assert_eq!(dedup::lookup(&store.inner, "", "unsequenced", &alice, 0).await.unwrap(), None);
}

/// A request the apply loop saw sequenced is never settled, however far the domain moves
/// on. The mark finds the record by domain and root hash, so a request under another root
/// hash, or on another domain, is not marked, and settles.
#[tokio::test]
async fn a_request_seen_sequenced_is_never_settled() {
    let (_s, store) = start().await;
    let alice = parties(&["alice"]);
    record_skipped(&store, &dom(), 0, None, Some(500)).await.unwrap();
    dedup::record_pending(&store.inner, "", "seen", &alice, "default", &[1u8; 32], Some(1000), 1).await.unwrap();
    dedup::record_pending(&store.inner, "", "other-root", &alice, "default", &[2u8; 32], Some(1000), 1).await.unwrap();
    dedup::record_seen(&store.inner, "default", &[1u8; 32], 1).await.unwrap();
    dedup::record_seen(&store.inner, "elsewhere", &[2u8; 32], 1).await.unwrap();
    record_skipped(&store, &dom(), 1, None, Some(2000)).await.unwrap();
    assert_eq!(dedup::lookup(&store.inner, "", "seen", &alice, 0).await.unwrap(), Some(Recorded::Pending));
    assert_eq!(dedup::lookup(&store.inner, "", "other-root", &alice, 0).await.unwrap(), None);
}

/// A record with no `max_record_time`, as every record written before T4b, stays refused;
/// so does a record on a domain whose watermark carries no record time, or a record on
/// another domain than the one whose watermark moved.
#[tokio::test]
async fn only_the_records_own_domain_passing_its_maximum_settles_it() {
    let (_s, store) = start().await;
    let alice = parties(&["alice"]);
    let other = altcanton_model::DomainId::new("other").unwrap();
    record_skipped(&store, &dom(), 0, None, Some(500)).await.unwrap();
    record_skipped(&store, &other, 0, None, Some(500)).await.unwrap();
    dedup::record_pending(&store.inner, "", "no-max", &alice, "default", &[1u8; 32], None, 1).await.unwrap();
    dedup::record_pending(&store.inner, "", "elsewhere", &alice, "other", &[2u8; 32], Some(1000), 1).await.unwrap();
    dedup::record_pending(&store.inner, "", "here", &alice, "default", &[3u8; 32], Some(1000), 1).await.unwrap();
    record_skipped(&store, &dom(), 1, None, None).await.unwrap();
    assert_eq!(dedup::lookup(&store.inner, "", "here", &alice, 0).await.unwrap(), Some(Recorded::Pending),
        "a watermark without a record time");
    record_skipped(&store, &dom(), 2, None, Some(2000)).await.unwrap();
    assert_eq!(dedup::lookup(&store.inner, "", "no-max", &alice, 0).await.unwrap(), Some(Recorded::Pending));
    assert_eq!(dedup::lookup(&store.inner, "", "elsewhere", &alice, 0).await.unwrap(), Some(Recorded::Pending));
    assert_eq!(dedup::lookup(&store.inner, "", "here", &alice, 0).await.unwrap(), None);
}

/// Every path that moves the watermark writes the sequence's record time beside it: a
/// skipped sequence, an applied transaction, a verdict with nothing to write, and a
/// topology sequence. A path that dropped it would leave the watermark's time behind,
/// and settle nothing; one that kept a stale time would settle too late.
#[tokio::test]
async fn every_path_that_moves_the_watermark_writes_its_record_time() {
    use surrealdb::types::{Number, Value};
    let (_s, store) = start().await;
    let at = |n: i64| Value::Number(Number::Int(n));
    record_skipped(&store, &dom(), 0, None, Some(10)).await.unwrap();
    assert_eq!(watermark_record_time(&store).await, at(10));
    apply_views(&store, &dom(), 1, Hash([1u8; 32]), altcanton_view::Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64])),
        &[PartyId("alice".into())], vec![a_create_action("x1")], 0, None, Some(11)).await.unwrap();
    assert_eq!(watermark_record_time(&store).await, at(11));
    apply_views(&store, &dom(), 2, Hash([2u8; 32]), altcanton_view::Evidence::request(altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([7; 32]), [7; 64])),
        &[PartyId("alice".into())], vec![], 1, None, Some(12)).await.unwrap();
    assert_eq!(watermark_record_time(&store).await, at(12));
    altcanton_view::apply_topology(&store, &dom(), 3, &[], None, Some(13)).await.unwrap();
    assert_eq!(watermark_record_time(&store).await, at(13));
}
