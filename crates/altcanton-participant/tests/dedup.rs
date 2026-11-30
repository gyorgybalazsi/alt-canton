//! The participant's command deduplication, over its own database.

use std::sync::Mutex;
use std::time::Duration;

use altcanton_participant::dedup::{ChangeId, Dedup, DEFAULT_WINDOW};
use altcanton_store::testing::TestServer;
use altcanton_validation::Hash;
use tonic::Code;

async fn dedup() -> (TestServer, Dedup) {
    let server = TestServer::start().await;
    let store = server.store("p1").await;
    (server, Dedup::new(DEFAULT_WINDOW, store))
}

fn change(id: &str, act_as: &[&str]) -> ChangeId {
    ChangeId::new(id, &act_as.iter().map(|s| s.to_string()).collect::<Vec<_>>())
}

fn dom() -> altcanton_model::DomainId { altcanton_model::DomainId::default_domain() }

/// A dropped guard finishes in a spawned task, and holds the change in flight
/// until it has. Waits for that, and returns what a resend then reads.
async fn settled(d: &Dedup, c: &ChangeId) -> Result<(), tonic::Status> {
    for _ in 0..200 {
        match d.check(c).await {
            Err(e) if e.code() == Code::Aborted => tokio::time::sleep(Duration::from_millis(10)).await,
            other => return other,
        }
    }
    panic!("the change stayed in flight");
}

#[tokio::test]
async fn an_accepted_change_is_refused() {
    let (_s, d) = dedup().await;
    let c = change("c1", &["alice"]);
    let seq = Mutex::new(None);
    let mut p = d.begin(&c, &seq).await.unwrap();
    p.record(&dom(), &Hash([1; 32])).await.unwrap();
    p.accepted(4).await;
    let e = d.begin(&c, &seq).await.err().unwrap();
    assert_eq!(e.code(), Code::AlreadyExists);
    assert!(e.message().contains("committed at offset 4 on domain default"), "{}", e.message());
}

#[tokio::test]
async fn an_in_flight_change_is_refused() {
    let (_s, d) = dedup().await;
    let c = change("c1", &["alice"]);
    let seq = Mutex::new(None);
    let _held = d.begin(&c, &seq).await.unwrap();
    assert_eq!(d.begin(&c, &seq).await.err().unwrap().code(), Code::Aborted);
    assert_eq!(d.check(&c).await.unwrap_err().code(), Code::Aborted);
}

#[tokio::test]
async fn a_rejected_change_may_be_retried() {
    let (_s, d) = dedup().await;
    let c = change("c1", &["alice"]);
    let seq = Mutex::new(Some(3));
    let mut p = d.begin(&c, &seq).await.unwrap();
    p.record(&dom(), &Hash([1; 32])).await.unwrap();
    p.rejected().await;
    d.begin(&c, &seq).await.unwrap().rejected().await;
}

#[tokio::test]
async fn a_dropped_submission_frees_the_change_only_if_nothing_was_sequenced() {
    let (_s, d) = dedup().await;
    let c = change("c1", &["alice"]);
    let unsequenced = Mutex::new(None);
    let mut p = d.begin(&c, &unsequenced).await.unwrap();
    p.record(&dom(), &Hash([1; 32])).await.unwrap();
    drop(p);
    settled(&d, &c).await.unwrap();

    let sequenced = Mutex::new(Some(7));
    let mut p = d.begin(&c, &sequenced).await.unwrap();
    p.record(&dom(), &Hash([2; 32])).await.unwrap();
    drop(p);
    let e = settled(&d, &c).await.unwrap_err();
    assert_eq!(e.code(), Code::AlreadyExists);
    assert!(e.message().contains("at 7 and its outcome is unknown"), "{}", e.message());
}

/// A `pending` record a stopped node left behind reads as unknown after a
/// restart, and a refused `begin` leaves it as it was.
#[tokio::test]
async fn a_pending_record_no_submission_holds_reads_as_unknown() {
    let server = TestServer::start().await;
    let store = server.store("p1").await;
    let c = change("c1", &["alice"]);
    let seq = Mutex::new(None);
    {
        let before = Dedup::new(DEFAULT_WINDOW, store.clone());
        let mut p = before.begin(&c, &seq).await.unwrap();
        p.record(&dom(), &Hash([1; 32])).await.unwrap();
        // The node stops here: no answer, and no drop runs.
        std::mem::forget(p);
    }
    let after = Dedup::new(DEFAULT_WINDOW, store);
    let e = after.check(&c).await.unwrap_err();
    assert_eq!(e.code(), Code::AlreadyExists);
    assert!(e.message().contains("ended without an answer"), "{}", e.message());
    // A refused begin writes nothing and frees nothing.
    assert_eq!(after.begin(&c, &seq).await.err().unwrap().code(), Code::AlreadyExists);
    assert_eq!(after.check(&c).await.unwrap_err().code(), Code::AlreadyExists);
}

#[tokio::test]
async fn an_accepted_change_is_forgotten_once_the_window_passes() {
    let server = TestServer::start().await;
    let d = Dedup::new(Duration::from_millis(200), server.store("p1").await);
    let c = change("c1", &["alice"]);
    let seq = Mutex::new(None);
    let mut p = d.begin(&c, &seq).await.unwrap();
    p.record(&dom(), &Hash([1; 32])).await.unwrap();
    p.accepted(1).await;
    assert_eq!(d.check(&c).await.unwrap_err().code(), Code::AlreadyExists);
    tokio::time::sleep(Duration::from_millis(300)).await;
    d.check(&c).await.unwrap();
}
