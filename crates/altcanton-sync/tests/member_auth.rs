//! Issue #387: the sequencer authenticates its members by challenge, as Canton's
//! `MemberAuthenticationService` does. A real gRPC server in this process, a topology folded by
//! hand as the mediator would fold it, and the participant's own client.

use altcanton_chain::Orderer;
use altcanton_model::topology::{Mapping, Op, Topology, TopologyTransaction};
use altcanton_model::DomainId;
use altcanton_participant::client::MemberClient;
use altcanton_proto::crypto::{encode_key, encode_signature};
use altcanton_proto::topology::encode_topology_transaction_bytes;
use altcanton_proto::{AuthenticateRequest, ChallengeRequest, Envelope, SequencedMessage,
    SequencerAuthenticationClient, SequencerAuthenticationServer, SequencerClient, SequencerServer,
    SubmitRequest, SubscribeRequest, MEMBER_TOKEN_METADATA};
use altcanton_sync::member_auth::{token_header, Limits};
use altcanton_sync::topology::TopologyKey;
use altcanton_sync::{MemberAuth, MemberAuthMode, MemberAuthService, SequencerHandle, SequencerService,
    SharedTopology, SYNCHRONIZER};
use altcanton_validation::signature::{member_auth_hash, public_key, SigningKey};
use altcanton_validation::testing::{member_key, topology_key, topology_public};
use altcanton_validation::topology::{co_sign, sign};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tokio_stream::StreamExt;
use tonic::transport::Channel;
use tonic::Code;

const MEDIATOR: &str = "mediator";

fn domain() -> DomainId { DomainId::default_domain() }

/// A sequencer with member authentication, its topology, and its address.
struct Node {
    url: String,
    handle: SequencerHandle,
    topology: SharedTopology,
    /// The sequence the next hand-folded topology message takes.
    next: u64,
}

async fn start(mode: MemberAuthMode, genesis: Topology, limits: Limits) -> Node {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let handle = SequencerHandle::spawn_on(domain(), MEDIATOR, 64);
    let topology = SharedTopology::new(genesis);
    let auth = MemberAuth::new(mode, domain(), MEDIATOR, topology.clone(), limits);
    tokio::spawn(tonic::transport::Server::builder()
        .add_service(SequencerServer::new(SequencerService::with_member_auth(handle.clone(), auth.clone())))
        .add_service(SequencerAuthenticationServer::new(MemberAuthService::new(auth)))
        .serve_with_incoming(TcpListenerStream::new(listener)));
    Node { url, handle, topology, next: 0 }
}

async fn on(genesis: Topology) -> Node { start(MemberAuthMode::On, genesis, Limits::default()).await }

impl Node {
    /// Fold `tx` as the mediator folds an ordered topology transaction: signed by the topology
    /// key, co-signed by `co`.
    fn fold(&mut self, tx: TopologyTransaction, co: &[&SigningKey]) {
        let mut signed = sign(&topology_key(), &domain(), tx.clone());
        for k in co {
            signed.co_signatures.push(co_sign(k, &domain(), &tx));
        }
        let msg = SequencedMessage { sequence: self.next, sender: SYNCHRONIZER.into(),
            envelopes: vec![Envelope::broadcast(encode_topology_transaction_bytes(&signed))],
            domain: domain().as_str().into(), ..Default::default() };
        self.next += 1;
        let before = self.topology.read().topology.members(u64::MAX);
        self.topology.fold_message(SYNCHRONIZER, Some(&TopologyKey { domain: domain(), key: topology_public() }), &msg);
        assert_ne!(before, self.topology.read().topology.members(u64::MAX), "the fold changed nothing");
    }

    fn admit(&mut self, id: &str, serial: u32, key: &SigningKey, co: &[&SigningKey]) {
        let mut all = vec![key];
        all.extend_from_slice(co);
        self.fold(TopologyTransaction { op: Op::Replace, serial,
            mapping: Mapping::Member { id: id.into(), key: Some(public_key(key)) } }, &all);
    }

    fn remove(&mut self, id: &str, serial: u32, key: &SigningKey) {
        self.fold(TopologyTransaction { op: Op::Remove, serial,
            mapping: Mapping::Member { id: id.into(), key: Some(public_key(key)) } }, &[]);
    }

    async fn member(&self, id: &str, key: SigningKey) -> MemberClient {
        MemberClient::connect(&self.url, None, id.into(), domain(), Arc::new(key)).await.unwrap()
    }

    async fn auth_client(&self) -> SequencerAuthenticationClient<Channel> {
        SequencerAuthenticationClient::connect(self.url.clone()).await.unwrap()
    }

    async fn sequencer(&self) -> SequencerClient<Channel> {
        SequencerClient::connect(self.url.clone()).await.unwrap()
    }
}

/// A token for `id`, the long way: challenge, sign, authenticate.
async fn token(n: &Node, id: &str, key: &SigningKey) -> Vec<u8> {
    try_token(n, id, key).await.unwrap()
}

/// [`token`], or the status that refused it.
async fn try_token(n: &Node, id: &str, key: &SigningKey) -> Result<Vec<u8>, tonic::Status> {
    let mut c = n.auth_client().await;
    let nonce = c.challenge(ChallengeRequest { member: id.into(), key: Some(encode_key(key.public_key())) })
        .await?.into_inner().nonce;
    let sig = key.sign(&member_auth_hash(&domain(), &nonce.as_slice().try_into().unwrap()));
    Ok(c.authenticate(AuthenticateRequest { member: id.into(), nonce, key: Some(encode_key(key.public_key())),
        signature: Some(encode_signature(&sig)) }).await?.into_inner().token)
}

/// A stream opened with `token` as `id`.
async fn stream_with(n: &Node, id: &str, token: &[u8]) -> Result<tonic::Streaming<SequencedMessage>, tonic::Status> {
    Ok(n.sequencer().await.subscribe(with_token(SubscribeRequest { subscriber: id.into() }, token)).await?.into_inner())
}

fn with_token<T>(msg: T, token: &[u8]) -> tonic::Request<T> {
    let mut r = tonic::Request::new(msg);
    r.metadata_mut().insert(MEMBER_TOKEN_METADATA, token_header(token).parse().unwrap());
    r
}

fn submit(sender: &str) -> SubmitRequest {
    SubmitRequest { sender: sender.into(), envelopes: vec![Envelope::broadcast(vec![7])], ..Default::default() }
}

/// The next delivery, or the error that ended the stream, within a few seconds.
async fn next(s: &mut tonic::Streaming<SequencedMessage>) -> Option<Result<SequencedMessage, tonic::Status>> {
    tokio::time::timeout(Duration::from_secs(5), s.next()).await.expect("the stream answered in time")
}

/// The acceptance criteria's happy path: a member authenticates with its topology key, and its
/// token opens both calls.
#[tokio::test]
async fn a_member_authenticates_and_its_token_opens_submit_and_subscribe() {
    let mut n = on(Topology::genesis()).await;
    n.admit("p1", 1, &member_key("p1"), &[]);
    let mut p1 = n.member("p1", member_key("p1")).await;
    let mut stream = p1.subscribe().await.unwrap();
    let seq = p1.submit("p1".into(), vec![Envelope::broadcast(vec![1])]).await.unwrap();
    let got = next(&mut stream).await.unwrap().unwrap();
    assert_eq!((got.sequence, got.sender.as_str()), (seq, "p1"));
}

/// Without a token, neither call reaches the sequencer.
#[tokio::test]
async fn a_call_without_a_token_is_refused() {
    let mut n = on(Topology::genesis()).await;
    n.admit("p1", 1, &member_key("p1"), &[]);
    let mut c = n.sequencer().await;
    assert_eq!(SequencerClient::submit(&mut c, submit("p1")).await.unwrap_err().code(), Code::Unauthenticated);
    assert_eq!(c.subscribe(SubscribeRequest { subscriber: "p1".into() }).await.unwrap_err().code(),
        Code::Unauthenticated);
    // A token that is not one the sequencer issued is no better.
    assert_eq!(SequencerClient::submit(&mut c, with_token(submit("p1"), &[9; 32])).await.unwrap_err().code(), Code::Unauthenticated);
}

/// From #398: a subscriber that names another member is refused, and so is a submit as one.
#[tokio::test]
async fn a_token_cannot_submit_or_subscribe_as_another_member() {
    let mut n = on(Topology::genesis()).await;
    n.admit("p1", 1, &member_key("p1"), &[]);
    n.admit("p2", 1, &member_key("p2"), &[]);
    let t = token(&n, "p1", &member_key("p1")).await;
    let mut c = n.sequencer().await;
    assert_eq!(SequencerClient::submit(&mut c, with_token(submit("p2"), &t)).await.unwrap_err().code(), Code::PermissionDenied);
    assert_eq!(c.subscribe(with_token(SubscribeRequest { subscriber: "p2".into() }, &t)).await.unwrap_err().code(),
        Code::PermissionDenied);
    // The same token as its own member passes, so the refusals above were about the name.
    SequencerClient::submit(&mut c, with_token(submit("p1"), &t)).await.unwrap();
}

/// From #398: a nonce is single-use. And until it is used, every challenge gets the same one.
#[tokio::test]
async fn a_nonce_is_reused_until_consumed_and_then_single_use() {
    let mut n = on(Topology::genesis()).await;
    n.admit("p1", 1, &member_key("p1"), &[]);
    let key = member_key("p1");
    let mut c = n.auth_client().await;
    let ask = || ChallengeRequest { member: "p1".into(), key: None };
    let nonce = c.challenge(ask()).await.unwrap().into_inner().nonce;
    assert_eq!(nonce.len(), 32);
    assert_eq!(c.challenge(ask()).await.unwrap().into_inner().nonce, nonce, "the nonce is reused until consumed");
    let sig = encode_signature(&key.sign(&member_auth_hash(&domain(), &nonce.as_slice().try_into().unwrap())));
    let auth = |nonce: Vec<u8>| AuthenticateRequest { member: "p1".into(), nonce, key: None, signature: Some(sig.clone()) };
    let first = c.authenticate(auth(nonce.clone())).await.unwrap().into_inner();
    assert_eq!(first.token.len(), 32);
    assert!(!first.candidate);
    assert_eq!(c.authenticate(auth(nonce.clone())).await.unwrap_err().code(), Code::Unauthenticated,
        "a consumed nonce opens nothing");
    assert_ne!(c.challenge(ask()).await.unwrap().into_inner().nonce, nonce, "a consumed nonce is replaced");
}

/// The nonce expires: a later challenge gets a new one, and the old one opens nothing.
#[tokio::test]
async fn a_nonce_expires() {
    let limits = Limits { nonce_ttl: Duration::from_millis(200), ..Limits::default() };
    let mut n = start(MemberAuthMode::On, Topology::genesis(), limits).await;
    n.admit("p1", 1, &member_key("p1"), &[]);
    let key = member_key("p1");
    let mut c = n.auth_client().await;
    let nonce = c.challenge(ChallengeRequest { member: "p1".into(), key: None }).await.unwrap().into_inner().nonce;
    tokio::time::sleep(Duration::from_millis(400)).await;
    let sig = encode_signature(&key.sign(&member_auth_hash(&domain(), &nonce.as_slice().try_into().unwrap())));
    assert_eq!(c.authenticate(AuthenticateRequest { member: "p1".into(), nonce: nonce.clone(), key: None,
        signature: Some(sig) }).await.unwrap_err().code(), Code::Unauthenticated);
    assert_ne!(c.challenge(ChallengeRequest { member: "p1".into(), key: None }).await.unwrap().into_inner().nonce, nonce);
}

/// From #398: a signature by a key the member does not hold is refused, **and leaves the nonce
/// for the member**, as Canton's deferred removal does.
#[tokio::test]
async fn a_signature_by_another_key_is_refused_and_leaves_the_nonce() {
    let mut n = on(Topology::genesis()).await;
    n.admit("p1", 1, &member_key("p1"), &[]);
    let mut c = n.auth_client().await;
    let nonce = c.challenge(ChallengeRequest { member: "p1".into(), key: None }).await.unwrap().into_inner().nonce;
    let hash = member_auth_hash(&domain(), &nonce.as_slice().try_into().unwrap());
    let forged = encode_signature(&member_key("mallory").sign(&hash));
    assert_eq!(c.authenticate(AuthenticateRequest { member: "p1".into(), nonce: nonce.clone(), key: None,
        signature: Some(forged) }).await.unwrap_err().code(), Code::Unauthenticated);
    // Naming another key outright is refused before any signature is read.
    assert_eq!(c.authenticate(AuthenticateRequest { member: "p1".into(), nonce: nonce.clone(),
        key: Some(encode_key(member_key("mallory").public_key())),
        signature: Some(encode_signature(&member_key("mallory").sign(&hash))) }).await.unwrap_err().code(),
        Code::PermissionDenied);
    let good = encode_signature(&member_key("p1").sign(&hash));
    c.authenticate(AuthenticateRequest { member: "p1".into(), nonce, key: None, signature: Some(good) })
        .await.expect("the nonce survived the forgeries");
}

/// From #398: a signature over another domain's id is refused.
#[tokio::test]
async fn a_signature_over_another_domain_is_refused() {
    let mut n = on(Topology::genesis()).await;
    n.admit("p1", 1, &member_key("p1"), &[]);
    let mut c = n.auth_client().await;
    let nonce = c.challenge(ChallengeRequest { member: "p1".into(), key: None }).await.unwrap().into_inner().nonce;
    let other = DomainId::new("other").unwrap();
    let sig = encode_signature(&member_key("p1").sign(&member_auth_hash(&other, &nonce.as_slice().try_into().unwrap())));
    assert_eq!(c.authenticate(AuthenticateRequest { member: "p1".into(), nonce, key: None, signature: Some(sig) })
        .await.unwrap_err().code(), Code::Unauthenticated);
}

/// The mediator's name and `SYNCHRONIZER` cannot be claimed over gRPC, even where the topology
/// holds a key for them, as a chain genesis does for the mediator.
#[tokio::test]
async fn the_mediator_and_the_synchronizer_cannot_be_claimed() {
    let genesis = Topology::genesis_with_members([(MEDIATOR.to_string(), Some(public_key(&member_key(MEDIATOR)))),
        (SYNCHRONIZER.to_string(), Some(public_key(&member_key(SYNCHRONIZER))))]);
    let n = on(genesis).await;
    let mut c = n.auth_client().await;
    for name in [MEDIATOR, SYNCHRONIZER] {
        let key = member_key(name);
        let refused = c.challenge(ChallengeRequest { member: name.into(), key: Some(encode_key(key.public_key())) })
            .await.unwrap_err();
        assert_eq!(refused.code(), Code::PermissionDenied, "{name}");
        let sig = encode_signature(&key.sign(&member_auth_hash(&domain(), &[0; 32])));
        assert_eq!(c.authenticate(AuthenticateRequest { member: name.into(), nonce: vec![0; 32], key: None,
            signature: Some(sig) }).await.unwrap_err().code(), Code::PermissionDenied, "{name}");
    }
}

/// A member admitted without a key cannot authenticate, as a member or as a candidate.
#[tokio::test]
async fn a_keyless_member_cannot_authenticate() {
    let n = on(Topology::genesis_with_members([("p1".to_string(), None)])).await;
    let mut c = n.auth_client().await;
    assert_eq!(c.challenge(ChallengeRequest { member: "p1".into(), key: Some(encode_key(member_key("p1").public_key())) })
        .await.unwrap_err().code(), Code::FailedPrecondition);
}

/// From #398 and the acceptance criteria: removing a member drops its tokens and closes its
/// stream, with a status that says why.
#[tokio::test]
async fn removing_a_member_drops_its_tokens_and_closes_its_stream() {
    let mut n = on(Topology::genesis()).await;
    n.admit("p1", 1, &member_key("p1"), &[]);
    let t = token(&n, "p1", &member_key("p1")).await;
    let mut c = n.sequencer().await;
    let mut stream = c.subscribe(with_token(SubscribeRequest { subscriber: "p1".into() }, &t)).await.unwrap().into_inner();
    n.remove("p1", 2, &member_key("p1"));
    let end = next(&mut stream).await.expect("an error, not a silent end").unwrap_err();
    assert_eq!(end.code(), Code::Unauthenticated, "{end}");
    assert!(next(&mut stream).await.is_none(), "the stream ends after it");
    assert_eq!(SequencerClient::submit(&mut c, with_token(submit("p1"), &t)).await.unwrap_err().code(), Code::Unauthenticated);
    assert_eq!(c.subscribe(with_token(SubscribeRequest { subscriber: "p1".into() }, &t)).await.unwrap_err().code(),
        Code::Unauthenticated);
}

/// Replacing a member's key does the same to every token and stream under the old key, and the
/// new key authenticates.
#[tokio::test]
async fn replacing_a_members_key_drops_its_tokens_and_closes_its_stream() {
    let mut n = on(Topology::genesis()).await;
    let (old, new) = (member_key("p1"), member_key("p1-rotated"));
    n.admit("p1", 1, &old, &[]);
    let t = token(&n, "p1", &old).await;
    let mut c = n.sequencer().await;
    let mut stream = c.subscribe(with_token(SubscribeRequest { subscriber: "p1".into() }, &t)).await.unwrap().into_inner();
    n.admit("p1", 2, &new, &[&old]);
    assert_eq!(next(&mut stream).await.unwrap().unwrap_err().code(), Code::Unauthenticated);
    assert_eq!(SequencerClient::submit(&mut c, with_token(submit("p1"), &t)).await.unwrap_err().code(), Code::Unauthenticated);
    let fresh = token(&n, "p1", &new).await;
    SequencerClient::submit(&mut c, with_token(submit("p1"), &fresh)).await.unwrap();
}

/// A change to another member leaves this member's stream and token alone.
#[tokio::test]
async fn another_members_removal_leaves_a_stream_alone() {
    let mut n = on(Topology::genesis()).await;
    n.admit("p1", 1, &member_key("p1"), &[]);
    n.admit("p2", 1, &member_key("p2"), &[]);
    let t = token(&n, "p1", &member_key("p1")).await;
    let mut c = n.sequencer().await;
    let mut stream = c.subscribe(with_token(SubscribeRequest { subscriber: "p1".into() }, &t)).await.unwrap().into_inner();
    n.remove("p2", 2, &member_key("p2"));
    let seq = SequencerClient::submit(&mut c, with_token(submit("p1"), &t)).await.unwrap().into_inner().sequence;
    assert_eq!(next(&mut stream).await.unwrap().unwrap().sequence, seq);
}

/// The departure the issue names: an expired token is refused for a submit, but a stream opened
/// with it keeps running, because a participant stops when its stream ends.
#[tokio::test]
async fn an_expired_token_is_refused_but_a_running_stream_is_not_cut() {
    let limits = Limits { token_ttl: Duration::from_millis(300), ..Limits::default() };
    let mut n = start(MemberAuthMode::On, Topology::genesis(), limits).await;
    n.admit("p1", 1, &member_key("p1"), &[]);
    let t = token(&n, "p1", &member_key("p1")).await;
    let mut c = n.sequencer().await;
    let mut stream = c.subscribe(with_token(SubscribeRequest { subscriber: "p1".into() }, &t)).await.unwrap().into_inner();
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(SequencerClient::submit(&mut c, with_token(submit("p1"), &t)).await.unwrap_err().code(), Code::Unauthenticated);
    let seq = n.handle.submit("p2".into(), vec![Envelope::broadcast(vec![3])]).await.unwrap();
    assert_eq!(next(&mut stream).await.unwrap().unwrap().sequence, seq, "the stream outlived its token");
}

/// A member that authenticates again past the per-member bound loses its oldest token, and the
/// participant's client authenticates again by itself when the sequencer refuses its token.
#[tokio::test]
async fn the_client_authenticates_again_when_its_token_is_refused() {
    let limits = Limits { max_tokens_per_member: 1, ..Limits::default() };
    let mut n = start(MemberAuthMode::On, Topology::genesis(), limits).await;
    n.admit("p1", 1, &member_key("p1"), &[]);
    let p1 = n.member("p1", member_key("p1")).await;
    p1.submit("p1".into(), vec![Envelope::broadcast(vec![1])]).await.unwrap();
    let held = p1.session.token().await.unwrap();
    // A second authentication evicts the first token.
    let _second = token(&n, "p1", &member_key("p1")).await;
    let mut raw = n.sequencer().await;
    let mut r = tonic::Request::new(submit("p1"));
    r.metadata_mut().insert(MEMBER_TOKEN_METADATA, held.parse().unwrap());
    assert_eq!(SequencerClient::submit(&mut raw, r).await.unwrap_err().code(), Code::Unauthenticated, "the first token was evicted");
    p1.submit("p1".into(), vec![Envelope::broadcast(vec![2])]).await
        .expect("the client authenticated again and the retry passed");
    assert_ne!(p1.session.token().await.unwrap(), held);
}

/// Onboarding: a name the topology does not hold yet subscribes as a candidate with its key,
/// may not submit, and keeps its stream once the domain admits it under that key. The stream
/// carries the admitting transaction itself, which is why it had to exist first.
#[tokio::test]
async fn a_candidate_subscribes_before_admission_and_keeps_its_stream() {
    let limits = Limits { admission_wait: Duration::from_millis(200), ..Limits::default() };
    let mut n = start(MemberAuthMode::On, Topology::genesis(), limits).await;
    let mut p1 = n.member("p1", member_key("p1")).await;
    let mut stream = p1.subscribe().await.unwrap();
    let refused = p1.submit("p1".into(), vec![Envelope::broadcast(vec![1])]).await.unwrap_err();
    assert!(refused.to_string().contains("not a member yet"), "{refused}");
    let seq = n.handle.submit("p2".into(), vec![Envelope::broadcast(vec![1])]).await.unwrap();
    assert_eq!(next(&mut stream).await.unwrap().unwrap().sequence, seq, "a candidate receives the stream");
    n.admit("p1", 1, &member_key("p1"), &[]);
    let seq = p1.submit("p1".into(), vec![Envelope::broadcast(vec![2])]).await.expect("admitted, it submits");
    assert_eq!(next(&mut stream).await.unwrap().unwrap().sequence, seq, "the candidate's stream survived admission");
    // And it is a member's stream now: removal closes it.
    n.remove("p1", 2, &member_key("p1"));
    assert_eq!(next(&mut stream).await.unwrap().unwrap_err().code(), Code::Unauthenticated);
}

/// A candidate's submit waits for the mediator's fold of its admission, which may land after the
/// participant's own fold.
#[tokio::test]
async fn a_candidates_submit_waits_for_its_admission() {
    let mut n = on(Topology::genesis()).await;
    let p1 = n.member("p1", member_key("p1")).await;
    p1.session.token().await.unwrap();
    let submitting = tokio::spawn({
        let p1 = p1.clone();
        async move { p1.submit("p1".into(), vec![Envelope::broadcast(vec![1])]).await }
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!submitting.is_finished());
    n.admit("p1", 1, &member_key("p1"), &[]);
    submitting.await.unwrap().expect("the submit passed once p1 was admitted");
}

/// The attack a candidate could make: claim a name before its participant does. The domain
/// admits the name under the participant's key, and the impostor's stream closes there.
#[tokio::test]
async fn a_candidate_admitted_under_another_key_loses_its_stream() {
    let mut n = on(Topology::genesis()).await;
    let mut impostor = n.member("p1", member_key("mallory")).await;
    let mut stream = impostor.subscribe().await.unwrap();
    n.admit("p1", 1, &member_key("p1"), &[]);
    assert_eq!(next(&mut stream).await.unwrap().unwrap_err().code(), Code::Unauthenticated);
    // The token the client still holds was revoked at the sequencer.
    let held = impostor.session.token().await.unwrap();
    let mut r = tonic::Request::new(SubscribeRequest { subscriber: "p1".into() });
    r.metadata_mut().insert(MEMBER_TOKEN_METADATA, held.parse().unwrap());
    assert_eq!(n.sequencer().await.subscribe(r).await.unwrap_err().code(), Code::Unauthenticated);
    // And it cannot authenticate again: p1 is a member now, under another key.
    impostor.session.forget().await;
    assert_eq!(impostor.session.token().await.unwrap_err().code(), Code::PermissionDenied);
}

/// Candidates cost memory before anyone admitted them, so their nonces are bounded.
#[tokio::test]
async fn candidates_are_bounded() {
    let limits = Limits { max_candidates: 2, ..Limits::default() };
    let n = start(MemberAuthMode::On, Topology::genesis(), limits).await;
    let mut c = n.auth_client().await;
    let key = Some(encode_key(member_key("x").public_key()));
    for name in ["c1", "c2"] {
        c.challenge(ChallengeRequest { member: name.into(), key: key.clone() }).await.unwrap();
    }
    assert_eq!(c.challenge(ChallengeRequest { member: "c3".into(), key: key.clone() }).await.unwrap_err().code(),
        Code::ResourceExhausted);
    // A candidate without a key is told to name one.
    assert_eq!(c.challenge(ChallengeRequest { member: "c1".into(), key: None }).await.unwrap_err().code(),
        Code::InvalidArgument);
}

/// `--member-auth off` believes every caller, as the sequencer did before #387.
#[tokio::test]
async fn off_believes_every_sender_and_subscriber() {
    let n = start(MemberAuthMode::Off, Topology::genesis(), Limits::default()).await;
    let mut c = n.sequencer().await;
    let mut stream = c.subscribe(SubscribeRequest { subscriber: "anyone".into() }).await.unwrap().into_inner();
    let seq = SequencerClient::submit(&mut c, submit(MEDIATOR)).await.unwrap().into_inner().sequence;
    assert_eq!(next(&mut stream).await.unwrap().unwrap().sequence, seq);
}

/// **The window between a fold and the revocation it causes.** Revocation runs in a task woken by
/// the fold; until it runs, a revoked token is still in the map. Both calls therefore judge the
/// token against the topology as it stands, and this test calls them before that task can run
/// (one thread, no `.await` between the fold and the call). Without the check at `Subscribe`, a
/// removed member's token opens a new stream here, and nothing else catches it.
#[tokio::test(flavor = "current_thread")]
async fn a_fold_not_yet_applied_to_the_tokens_still_refuses_them() {
    let mut n = Node { url: String::new(), handle: SequencerHandle::spawn_on(domain(), MEDIATOR, 8),
        topology: SharedTopology::new(Topology::genesis()), next: 0 };
    let auth = MemberAuth::new(MemberAuthMode::On, domain(), MEDIATOR, n.topology.clone(), Limits::default());
    n.admit("p1", 1, &member_key("p1"), &[]);
    let key = member_key("p1");
    let nonce = auth.challenge("p1", None).unwrap().nonce;
    let sig = key.sign(&member_auth_hash(&domain(), &nonce.as_slice().try_into().unwrap()));
    let token = auth.authenticate("p1", &nonce, None, &sig).unwrap().token;
    let mut md = tonic::metadata::MetadataMap::new();
    md.insert(MEMBER_TOKEN_METADATA, token_header(&token).parse().unwrap());
    assert!(auth.authorize_subscribe(&md, "p1").unwrap().is_some(), "the control: the token opens a stream");
    n.remove("p1", 2, &key);
    assert_eq!(auth.authorize_subscribe(&md, "p1").unwrap_err().code(), Code::Unauthenticated);
    assert_eq!(auth.authorize_submit(&md, "p1").await.unwrap_err().code(), Code::Unauthenticated);
}

/// From the review: a name the topology held once and removed is never a candidate's again, so
/// nobody can subscribe under a removed participant's name and receive its broadcasts.
#[tokio::test]
async fn a_removed_name_cannot_return_as_a_candidate() {
    let mut n = on(Topology::genesis()).await;
    n.admit("p1", 1, &member_key("p1"), &[]);
    n.remove("p1", 2, &member_key("p1"));
    for key in [member_key("p1"), member_key("mallory")] {
        assert_eq!(try_token(&n, "p1", &key).await.unwrap_err().code(), Code::FailedPrecondition);
    }
}

/// A name is checked before anything is stored for it.
#[tokio::test]
async fn an_empty_or_overlong_name_is_refused() {
    let n = on(Topology::genesis()).await;
    let key = member_key("x");
    for bad in [String::new(), "a".repeat(256), "p1\n".to_string()] {
        assert_eq!(try_token(&n, &bad, &key).await.unwrap_err().code(), Code::InvalidArgument, "{bad:?}");
    }
    try_token(&n, &"a".repeat(255), &key).await.expect("the control: 255 bytes is a name");
}

/// Candidates' tokens are bounded too, and an expired one frees its slot without waiting for a
/// sweep.
#[tokio::test]
async fn candidate_tokens_are_bounded_and_an_expired_one_frees_its_slot() {
    let limits = Limits { max_candidates: 1, token_ttl: Duration::from_millis(300), ..Limits::default() };
    let n = start(MemberAuthMode::On, Topology::genesis(), limits).await;
    token(&n, "c1", &member_key("c1")).await;
    assert_eq!(try_token(&n, "c2", &member_key("c2")).await.unwrap_err().code(), Code::ResourceExhausted);
    tokio::time::sleep(Duration::from_millis(400)).await;
    token(&n, "c2", &member_key("c2")).await;
}

/// An admitted candidate's token and stream are a member's from then on, so neither counts
/// against the candidates' bounds.
#[tokio::test]
async fn an_admitted_candidate_frees_its_candidate_slots() {
    let limits = Limits { max_candidates: 1, ..Limits::default() };
    let mut n = start(MemberAuthMode::On, Topology::genesis(), limits).await;
    let t = token(&n, "c1", &member_key("c1")).await;
    let _stream = stream_with(&n, "c1", &t).await.unwrap();
    assert_eq!(try_token(&n, "c2", &member_key("c2")).await.unwrap_err().code(), Code::ResourceExhausted);
    n.admit("c1", 1, &member_key("c1"), &[]);
    wait_for(|| async {
        match try_token(&n, "c2", &member_key("c2")).await {
            Ok(t2) => stream_with(&n, "c2", &t2).await.map(drop).is_ok(),
            Err(_) => false,
        }
    }).await;
}

/// Retry `ok` for a few seconds: what a fold causes lands in a task of its own.
async fn wait_for<F, Fut>(ok: F)
where
    F: Fn() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    for _ in 0..50 {
        if ok().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the condition never held");
}

/// One stream per candidate: a second subscription with the same name and key ends the first.
/// And candidates' streams are bounded, in case tokens expire faster than streams are swept.
#[tokio::test]
async fn a_candidate_holds_one_stream_and_candidate_streams_are_bounded() {
    let limits = Limits { max_candidates: 1, token_ttl: Duration::from_millis(300), ..Limits::default() };
    let n = start(MemberAuthMode::On, Topology::genesis(), limits).await;
    let t = token(&n, "c1", &member_key("c1")).await;
    let mut first = stream_with(&n, "c1", &t).await.unwrap();
    let mut second = stream_with(&n, "c1", &t).await.expect("the same candidate subscribes again");
    assert_eq!(next(&mut first).await.unwrap().unwrap_err().code(), Code::Unauthenticated, "the first stream ended");
    let seq = n.handle.submit("p9".into(), vec![Envelope::broadcast(vec![1])]).await.unwrap();
    assert_eq!(next(&mut second).await.unwrap().unwrap().sequence, seq);
    // c1's token expires and frees the token slot, but its stream stays until a sweep (60 s).
    tokio::time::sleep(Duration::from_millis(400)).await;
    let t2 = token(&n, "c2", &member_key("c2")).await;
    assert_eq!(stream_with(&n, "c2", &t2).await.unwrap_err().code(), Code::ResourceExhausted);
}

/// A candidate's stream ends when its token expires, unless it was admitted first.
#[tokio::test]
async fn a_candidates_stream_ends_at_its_token_expiry_unless_admitted() {
    let limits = Limits { token_ttl: Duration::from_millis(400), sweep_interval: Duration::from_millis(100),
        ..Limits::default() };
    let mut n = start(MemberAuthMode::On, Topology::genesis(), limits).await;
    let mut waiting = stream_with(&n, "c1", &token(&n, "c1", &member_key("c1")).await).await.unwrap();
    let mut admitted = stream_with(&n, "c2", &token(&n, "c2", &member_key("c2")).await).await.unwrap();
    n.admit("c2", 1, &member_key("c2"), &[]);
    assert_eq!(next(&mut waiting).await.unwrap().unwrap_err().code(), Code::Unauthenticated);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let seq = n.handle.submit("p9".into(), vec![Envelope::broadcast(vec![1])]).await.unwrap();
    assert_eq!(next(&mut admitted).await.unwrap().unwrap().sequence, seq, "an admitted stream outlives its token");
}

/// From the review: an impostor claiming a candidate's name under another key gets its own
/// nonce, cannot consume the real one, and its tokens do not evict the real candidate's.
#[tokio::test]
async fn an_impostor_neither_shares_nor_evicts_the_real_candidates_nonce_or_token() {
    let limits = Limits { max_tokens_per_member: 1, ..Limits::default() };
    let n = start(MemberAuthMode::On, Topology::genesis(), limits).await;
    let (real, fake) = (member_key("p1"), member_key("mallory"));
    let mut c = n.auth_client().await;
    let ask = |k: &SigningKey| ChallengeRequest { member: "p1".into(), key: Some(encode_key(k.public_key())) };
    let real_nonce = c.challenge(ask(&real)).await.unwrap().into_inner().nonce;
    let fake_nonce = c.challenge(ask(&fake)).await.unwrap().into_inner().nonce;
    assert_ne!(real_nonce, fake_nonce);
    let t_real = token(&n, "p1", &real).await;
    let t_fake = token(&n, "p1", &fake).await;
    stream_with(&n, "p1", &t_real).await.expect("the impostor's token did not evict the real one");
    stream_with(&n, "p1", &t_fake).await.unwrap();
}

/// A signature over a nonce that is not the live challenge is refused, and the live one survives.
#[tokio::test]
async fn a_valid_signature_over_another_nonce_is_refused() {
    let mut n = on(Topology::genesis()).await;
    n.admit("p1", 1, &member_key("p1"), &[]);
    let key = member_key("p1");
    let mut c = n.auth_client().await;
    let nonce = c.challenge(ChallengeRequest { member: "p1".into(), key: None }).await.unwrap().into_inner().nonce;
    let other = [0x55u8; 32];
    let sig = encode_signature(&key.sign(&member_auth_hash(&domain(), &other)));
    assert_eq!(c.authenticate(AuthenticateRequest { member: "p1".into(), nonce: other.to_vec(), key: None,
        signature: Some(sig) }).await.unwrap_err().code(), Code::Unauthenticated);
    let sig = encode_signature(&key.sign(&member_auth_hash(&domain(), &nonce.as_slice().try_into().unwrap())));
    c.authenticate(AuthenticateRequest { member: "p1".into(), nonce, key: None, signature: Some(sig) })
        .await.expect("the live challenge survived");
}

/// [`a_fold_not_yet_applied_to_the_tokens_still_refuses_them`] for a key replacement: until the
/// watcher runs, the old key's token is still in the map, and both calls must refuse it.
#[tokio::test(flavor = "current_thread")]
async fn a_key_replacement_not_yet_applied_to_the_tokens_still_refuses_them() {
    let mut n = Node { url: String::new(), handle: SequencerHandle::spawn_on(domain(), MEDIATOR, 8),
        topology: SharedTopology::new(Topology::genesis()), next: 0 };
    let auth = MemberAuth::new(MemberAuthMode::On, domain(), MEDIATOR, n.topology.clone(), Limits::default());
    let (old, new) = (member_key("p1"), member_key("p1-rotated"));
    n.admit("p1", 1, &old, &[]);
    let nonce = auth.challenge("p1", None).unwrap().nonce;
    let sig = old.sign(&member_auth_hash(&domain(), &nonce.as_slice().try_into().unwrap()));
    let token = auth.authenticate("p1", &nonce, None, &sig).unwrap().token;
    let mut md = tonic::metadata::MetadataMap::new();
    md.insert(MEMBER_TOKEN_METADATA, token_header(&token).parse().unwrap());
    auth.authorize_submit(&md, "p1").await.expect("the control: the token submits");
    n.admit("p1", 2, &new, &[&old]);
    assert_eq!(auth.authorize_subscribe(&md, "p1").unwrap_err().code(), Code::Unauthenticated);
    assert_eq!(auth.authorize_submit(&md, "p1").await.unwrap_err().code(), Code::Unauthenticated);
}

/// The client's subscribe authenticates again once, as its submit does, when the sequencer has
/// forgotten its token.
#[tokio::test]
async fn the_clients_subscribe_authenticates_again_when_its_token_is_refused() {
    let limits = Limits { max_tokens_per_member: 1, ..Limits::default() };
    let mut n = start(MemberAuthMode::On, Topology::genesis(), limits).await;
    n.admit("p1", 1, &member_key("p1"), &[]);
    let mut p1 = n.member("p1", member_key("p1")).await;
    let held = p1.session.token().await.unwrap();
    let _second = token(&n, "p1", &member_key("p1")).await;
    let mut stream = p1.subscribe().await.expect("the client authenticated again and the retry passed");
    assert_ne!(p1.session.token().await.unwrap(), held);
    let seq = n.handle.submit("p2".into(), vec![Envelope::broadcast(vec![1])]).await.unwrap();
    assert_eq!(next(&mut stream).await.unwrap().unwrap().sequence, seq);
}
