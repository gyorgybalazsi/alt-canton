//! Piece 6-2, the mediator half: H4's vote per (view, party), H8's check 4, and
//! addressing every host.
//!
//! **The vote-counting table runs over `Vote::count` directly**, so each row
//! names (n, t, votes in order) and the outcome, and the boundary sabotage rows
//! in the PR body each redden a row here. The aggregation tests below then show
//! the same rule reached through `on_response`, where a sender's permission and
//! a repeated vote are judged.

use altcanton_model::topology::{Mapping, Permission};
use altcanton_model::transaction::Create;
use altcanton_model::{fm, CodeRef, ContractId, DomainId, NonEmpty, PartyId, Seed, Topology};
use altcanton_sync::mediator::{check_tree, Aggregator, ConfirmationResponse, Ignored, Vote,
    ViewResponse};
use altcanton_validation::informee::{informee_tree, InformeeTree};
use altcanton_validation::reason::{ReasonCode, ViewRejection};
use altcanton_validation::testing::{keyed, signed_response};
use altcanton_validation::view::{CoreAction, CoreKind, Informee, Role, View};
use std::collections::BTreeSet;

use Permission::{Confirmation as C, Observation as O};

fn p(s: &str) -> PartyId { PartyId(s.into()) }

/// `n` confirmers at threshold `t`.
fn vote(n: usize, t: usize) -> Vote {
    Vote { threshold: t, confirmers: (0..n).map(|i| format!("h{i}")).collect(), ..Vote::default() }
}

/// One vote as the table writes it: `a` approve, `r` reject, `x` abstain.
fn cast(v: &mut Vote, c: char) -> Option<bool> {
    match c { 'a' => v.count(true, false), 'r' => v.count(false, false), 'x' => v.count(false, true),
        other => panic!("no vote {other}") }
}

/// Every row: n, t, the votes in order, and the outcome after the last one.
/// `None` means still open.
#[test]
fn the_vote_follows_cantons_rule_row_by_row() {
    let rows: &[(usize, usize, &str, Option<bool>)] = &[
        (1, 1, "a", Some(true)),
        (1, 1, "r", Some(false)),
        (1, 1, "x", Some(false)),   // today's rule: one abstain leaves 1-of-1 unreachable
        (3, 1, "a", Some(true)),    // 1-of-3: the first approve decides
        (3, 1, "r", Some(false)),   // and the first reject
        (3, 1, "x", None),          // a first abstain does not
        (3, 1, "xx", None),
        (3, 1, "xxx", Some(false)), // until no host could approve
        (3, 2, "ar", None),
        (3, 2, "ara", Some(true)),  // 2-of-3 with one dissenter approves
        (3, 2, "xx", Some(false)),  // 2-of-3 with two abstains is unreachable
        (3, 2, "x", None),          // one abstain leaves it reachable
        (4, 2, "aa", Some(true)),   // 2-of-4: the earlier outcome wins
        (4, 2, "rr", Some(false)),
        (4, 2, "rarra", Some(false)),
        (4, 2, "araa", Some(true)),
        (4, 3, "rx", Some(false)),  // 3-of-4 with two non-approvals is unreachable
        (4, 3, "r", None),
    ];
    for (n, t, votes, outcome) in rows {
        let mut v = vote(*n, *t);
        for c in votes.chars() { cast(&mut v, c); }
        assert_eq!(v.settled, *outcome, "{t}-of-{n}, votes {votes}");
    }
}

/// A settled party ignores every later vote, so a late dissent cannot reverse it.
#[test]
fn a_settled_party_counts_nothing_more() {
    let mut v = vote(3, 1);
    assert_eq!(cast(&mut v, 'a'), Some(true));
    assert_eq!(cast(&mut v, 'r'), None);
    assert_eq!((v.approvals, v.rejections, v.settled), (1, 0, Some(true)));
}

fn seed(b: u8) -> Seed { Seed([b; 32]) }

/// One view creating a contract alice signs, alice confirming and carol a plain
/// informee.
fn views() -> Vec<View> {
    vec![View {
        core: vec![CoreAction { node_seed: seed(1), parent: None,
            kind: CoreKind::Create(Create { salt: altcanton_model::Salt([0; 32]), created_at: 0, package: altcanton_model::PackageId([7; 32]),
                contract_id: ContractId("c0".into()), code_ref: CodeRef::new("m", "T"),
                signatories: NonEmpty::one(p("alice")), observers: vec![p("carol")],
                arguments: fm!{"n" => 1i64} }) }],
        inputs: vec![],
        informees: vec![Informee { party: p("alice"), role: Role::Confirming },
            Informee { party: p("carol"), role: Role::Plain }],
        threshold: 1,
        subviews: vec![],
    }]
}

fn tree() -> InformeeTree { informee_tree(&views(), &[p("alice")], LT) }

fn hosting(party: &str, threshold: u32, hosts: &[(&str, Permission)]) -> Mapping {
    Mapping::Hosting { party: p(party), threshold,
        hosts: hosts.iter().map(|(h, perm)| (h.to_string(), *perm)).collect() }
}

/// alice on p1, p2 and p3 to confirm, two of them to agree, and on p4 to
/// observe. carol on p5 alone.
fn topo() -> Topology {
    keyed(Topology::from_hostings([
        hosting("alice", 2, &[("p1", C), ("p2", C), ("p3", C), ("p4", O)]),
        hosting("carol", 1, &[("p5", C)]),
    ]))
}

fn agg(t: &InformeeTree, topo: &Topology) -> Aggregator {
    Aggregator::start("mediator", &DomainId::default_domain(), t, topo, 10, 0, 5, 1_000, 500)
}

fn answer(sender: &str, t: &InformeeTree, approve: bool) -> ConfirmationResponse {
    signed_response(ConfirmationResponse { signature: altcanton_model::Signature::unsigned(), sender: sender.into(),
        root_hash: t.root_hash, views: vec![ViewResponse { view_hash: t.views[0].view_hash,
            parties: vec![p("alice")], approve,
            reason: (!approve).then(|| ViewRejection::new(ReasonCode::RootAuthorization, "no")) }] },
        &DomainId::default_domain())
}

/// **H4 through the aggregation: one dissenting host neither blocks nor
/// decides**, and the verdict names the host of every counted vote, the
/// dissent included (H10).
#[test]
fn two_of_three_approves_over_one_dissent_and_names_every_counted_host() {
    let (t, topo) = (tree(), topo());
    let mut a = agg(&t, &topo);
    a.on_response(&answer("p1", &t, true), &topo);
    a.on_response(&answer("p2", &t, false), &topo);
    assert!(a.verdict().is_none(), "one approve and one dissent settle nothing at 2-of-3");
    a.on_response(&answer("p3", &t, true), &topo);
    let v = a.verdict().expect("two approves settle alice");
    assert!(v.approve, "{v:?}");
    let counted: Vec<(&str, bool)> = v.counted.iter().map(|c| (c.participant.as_str(), c.approve)).collect();
    assert_eq!(counted, vec![("p1", true), ("p2", false), ("p3", true)]);
}

/// Two rejecting hosts settle a 2-of-3 party as rejected, and the verdict.
#[test]
fn two_of_three_rejects_at_two_dissents() {
    let (t, topo) = (tree(), topo());
    let mut a = agg(&t, &topo);
    a.on_response(&answer("p1", &t, false), &topo);
    assert!(a.verdict().is_none());
    a.on_response(&answer("p2", &t, false), &topo);
    let v = a.verdict().expect("two rejections settle alice");
    assert!(!v.approve);
    assert_eq!(v.reject_view_hash, Some(t.views[0].view_hash));
}

/// **An observer does not vote** (H2), and a host's second vote is a
/// duplicate, whatever it says (H4).
#[test]
fn an_observer_does_not_vote_and_a_host_votes_once() {
    let (t, topo) = (tree(), topo());
    let mut a = agg(&t, &topo);
    let ignored = a.on_response(&answer("p4", &t, true), &topo);
    assert!(matches!(ignored.as_slice(), [Ignored::NotHosted { sender, .. }] if sender == "p4"),
        "{ignored:?}");
    a.on_response(&answer("p1", &t, true), &topo);
    let ignored = a.on_response(&answer("p1", &t, false), &topo);
    assert!(matches!(ignored.as_slice(), [Ignored::Duplicate { sender, .. }] if sender == "p1"),
        "{ignored:?}");
    let ignored = a.on_response(&answer("p1", &t, true), &topo);
    assert!(matches!(ignored.as_slice(), [Ignored::Duplicate { .. }]), "{ignored:?}");
    assert!(a.verdict().is_none(), "p1's one approve of two needed");
}

/// **A vote after its party settled is not counted** (H4, H10): the verdict
/// names the votes that settled each party and the dissent before them.
#[test]
fn a_vote_after_the_party_settled_is_not_counted() {
    // A second confirming party on the same view keeps the verdict open after
    // alice settles.
    let topo = keyed(Topology::from_hostings([
        hosting("alice", 1, &[("p1", C), ("p2", C)]),
        hosting("carol", 1, &[("p5", C)]),
    ]));
    let mut views = views();
    views[0].informees[1].role = Role::Confirming;
    views[0].threshold = 2;
    let t = informee_tree(&views, &[p("alice")], LT);
    let mut a = agg(&t, &topo);
    a.on_response(&answer("p1", &t, true), &topo);
    a.on_response(&answer("p2", &t, false), &topo);
    assert!(a.verdict().is_none(), "alice settled at p1's approve; p2's reject is late");
    let carol = signed_response(ConfirmationResponse { signature: altcanton_model::Signature::unsigned(), sender: "p5".into(),
        root_hash: t.root_hash, views: vec![ViewResponse { view_hash: t.views[0].view_hash,
            parties: vec![p("carol")], approve: true, reason: None }] }, &DomainId::default_domain());
    a.on_response(&carol, &topo);
    let v = a.verdict().expect("both parties settled");
    assert!(v.approve);
    assert!(v.counted.iter().all(|c| c.participant != "p2"), "{:?}", v.counted);
}

/// **H8's check 4**: a confirming party whose confirming hosts cannot reach its
/// threshold, or that has only observers, is refused before any vote.
#[test]
fn check_four_refuses_a_party_its_confirming_hosts_cannot_settle() {
    let t = tree();
    let short = Topology::from_hostings([hosting("alice", 3, &[("p1", C), ("p2", C), ("p3", O)]),
        hosting("carol", 1, &[("p5", C)])]);
    assert_eq!(check_tree(&t, &short, 0).unwrap_err().code, ReasonCode::UnanswerableView);
    let watching = Topology::from_hostings([hosting("alice", 1, &[("p1", O)]),
        hosting("carol", 1, &[("p5", C)])]);
    assert_eq!(check_tree(&t, &watching, 0).unwrap_err().code, ReasonCode::UnanswerableView);
    let enough = Topology::from_hostings([hosting("alice", 2, &[("p1", C), ("p2", C), ("p3", O)]),
        hosting("carol", 1, &[("p5", C)])]);
    assert_eq!(check_tree(&t, &enough, 0), Ok(()), "the boundary: t equal to the confirming hosts");
}

/// **Every host is a recipient, observers included**, so every co-host holds
/// what its party holds and receives the verdict that settles it.
#[test]
fn every_host_of_every_informee_receives_the_verdict() {
    let (t, topo) = (tree(), topo());
    let a = agg(&t, &topo);
    let recipients: BTreeSet<&str> = a.recipients().keys().map(String::as_str).collect();
    assert_eq!(recipients, BTreeSet::from(["p1", "p2", "p3", "p4", "p5"]));
}

/// A ledger time for a request built by hand (the ledger time design, L2). The
/// mediator checks no time.
const LT: i64 = 1_764_000_000_000_000;
