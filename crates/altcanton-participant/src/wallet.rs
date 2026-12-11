//! Piece 5-3, K5: an external party's wallet. Its key never reaches a participant.
//!
//! The participant's `Prepare` interprets and decomposes, keeps the request, and answers with
//! the root hash, the domain, the submitters, the ledger time and the root views. The wallet
//! decodes the views, **recomputes the root hash from them** and the ledger time, signs `party_hash(domain, root_hash)` with the party's
//! own keys, as many as its key set's threshold (#306 A4b), and sends `Execute`. A participant that answered with a root hash its views do not
//! produce gets no signature.
//!
//! **Stage P4 of #315 (R14): the wallet onboards its party too.** The participant's
//! `GenerateExternalPartyTopology` builds the party's key set and its hosting; the wallet decodes
//! them, **checks they are exactly what it asked for** (its own key, the name it chose, one host
//! with `Confirmation`) and recomputes each signing hash for the domain named, then signs both with
//! the party's key and sends `AllocateExternalParty`. A participant that answered with anything
//! else gets no signature.
//!
//! **The wallet trusts the views to the extent that it recomputes the root hash from them** (the
//! piece 5 design, section 11). It does not re-interpret the commands, so it cannot tell whether
//! those views are what the commands produce.

use altcanton_auth::layer::Bearer;
use altcanton_model::{DomainId, PartyId};
use altcanton_proto::confirmation::{decode_full_view, encode_party_signature};
use altcanton_model::topology::{Mapping, Op, PartyKeys, Permission, TopologyTransaction};
use altcanton_proto::admin::allocate_external_party_request::SignedTransaction;
use altcanton_proto::admin::party_management_service_client::PartyManagementServiceClient;
use altcanton_proto::admin::{AllocateExternalPartyRequest, AllocateExternalPartyResponse,
    GenerateExternalPartyTopologyRequest, GenerateExternalPartyTopologyResponse};
use altcanton_proto::participant::submission_client::SubmissionClient;
use altcanton_proto::participant::{ExecuteRequest, PrepareReassignResponse, PrepareResponse,
    ReassignRequest, ReassignResponse, SubmitCommandsRequest, SubmitCommandsResponse};
use altcanton_validation::reassignment::{root_hash_of, ReassignmentEnvelope};
use altcanton_validation::hash::{root_hash, view_hash};
use altcanton_validation::signature::{party_hash, sign};
use altcanton_validation::topology::SigningKey;
use altcanton_validation::view::{CoreKind, View};
use altcanton_validation::Hash;
use tonic::transport::Channel;

/// A prepared request the wallet has checked, and would sign.
#[derive(Debug)]
pub struct Reviewed {
    pub domain: DomainId,
    pub root_hash: Hash,
    pub submitters: Vec<PartyId>,
    /// The ledger time design, L2 and Q12: the time the participant interpreted the request at,
    /// which the root hash covers, so the wallet signs a time it has seen. It is not compared with
    /// the wallet's own clock: a Solana domain's time may sit further from it than the tolerance.
    pub ledger_time: i64,
    pub views: Vec<View>,
}

/// Why a wallet signs nothing.
#[derive(Debug)]
pub enum WalletError {
    /// The participant's answer does not decode.
    Malformed(String),
    /// The root hash the participant claims is not the one its views and submitters produce.
    RootMismatch { claimed: Hash, recomputed: Hash },
    /// The party this wallet signs for is not among the request's submitters.
    NotSubmitter(PartyId),
    /// The participant refused `Prepare` or `Execute`.
    Refused(tonic::Status),
    /// The onboarding the participant generated is not the one the wallet asked for (R14).
    BadOnboarding(String),
}

impl std::fmt::Display for WalletError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WalletError::Malformed(why) => write!(f, "the prepared request does not decode: {why}"),
            WalletError::RootMismatch { claimed, recomputed } => write!(f,
                "the participant claims root hash {claimed}, and its views produce {recomputed}"),
            WalletError::NotSubmitter(p) => write!(f, "{} is not a submitter of this request", p.0),
            WalletError::Refused(s) => write!(f, "the participant refused: {:?}: {}", s.code(), s.message()),
            WalletError::BadOnboarding(why) => write!(f, "the generated onboarding is not the one asked for: {why}"),
        }
    }
}

impl std::error::Error for WalletError {}

/// Decode a `Prepare` answer and recompute its root hash. The one check a wallet can make.
pub fn review(response: &PrepareResponse) -> Result<Reviewed, WalletError> {
    let domain = DomainId::new(&response.domain)
        .map_err(|e| WalletError::Malformed(format!("domain: {e}")))?;
    let claimed = Hash(response.root_hash.as_slice().try_into().map_err(|_| WalletError::Malformed(
        format!("root_hash must be 32 bytes, got {}", response.root_hash.len())))?);
    let submitters: Vec<PartyId> = response.submitters.iter().cloned().map(PartyId).collect();
    let views = response.views.iter().map(decode_full_view).collect::<Result<Vec<_>, _>>()
        .map_err(|e| WalletError::Malformed(format!("{e:?}")))?;
    let ledger_time = response.ledger_time
        .ok_or_else(|| WalletError::Malformed("no ledger_time".to_string()))?;
    let recomputed = root_hash(&views.iter().map(view_hash).collect::<Vec<_>>(), &submitters, ledger_time);
    if recomputed != claimed {
        return Err(WalletError::RootMismatch { claimed, recomputed });
    }
    Ok(Reviewed { domain, root_hash: recomputed, submitters, ledger_time, views })
}

/// The `Execute` call for a reviewed request, signed by each of `party`'s own `keys`:
/// as many as its key set's threshold (#306 A4b), one for a single key.
pub fn execute_request(reviewed: &Reviewed, party: &PartyId, keys: &[&SigningKey])
    -> Result<ExecuteRequest, WalletError>
{
    if !reviewed.submitters.contains(party) {
        return Err(WalletError::NotSubmitter(party.clone()));
    }
    Ok(ExecuteRequest {
        root_hash: reviewed.root_hash.0.to_vec(),
        domain: reviewed.domain.as_str().to_string(),
        party_signatures: signatures(&reviewed.domain, &reviewed.root_hash, party, keys),
        // Empty: the participant takes the token's user (#317, D7).
        user_id: String::new(),
    })
}

/// Each key's signature over the party hash, under `party`.
fn signatures(domain: &DomainId, root_hash: &Hash, party: &PartyId, keys: &[&SigningKey])
    -> Vec<altcanton_proto::confirmation_proto::PartySignature>
{
    let hash = party_hash(domain, root_hash);
    keys.iter().map(|k| encode_party_signature(party, &sign(k, &hash))).collect()
}

/// An action's interface, for the summary (#264, I6): a choice exercised through an interface
/// is another choice than the template's of the same name, so the signer sees which, and the
/// interface build that runs it.
fn through(i: &Option<altcanton_model::transaction::InterfaceRef>) -> String {
    match i {
        None => String::new(),
        Some(i) => format!(" through {}:{} (build {})", i.code_ref.module, i.code_ref.name, i.package.to_hex()),
    }
}

/// One line per root action, for a person deciding whether to sign.
pub fn summary(reviewed: &Reviewed) -> Vec<String> {
    fn line(v: &View, depth: usize, out: &mut Vec<String>) {
        for c in &v.core {
            let what = match &c.kind {
                CoreKind::Create(cr) => format!("create {}:{} as {}", cr.code_ref.module, cr.code_ref.name,
                    cr.contract_id.0),
                CoreKind::Exercise(ex) => format!("exercise {}{} on {}{}",
                    if ex.consuming { "" } else { "non-consuming " }, ex.choice, ex.target.0,
                    through(&ex.interface)),
                CoreKind::Fetch(f) => format!("fetch {}{}", f.target.0, through(&f.interface)),
            };
            out.push(format!("{}{what}", "  ".repeat(depth)));
        }
        for s in &v.subviews {
            line(&s.view, depth + 1, out);
        }
    }
    let mut out = Vec::new();
    for v in &reviewed.views {
        line(v, 0, &mut out);
    }
    out
}

/// `Prepare`, review, sign and `Execute`: one external party's submission. The reviewed request
/// comes back beside the outcome, so a caller can show what was signed.
pub async fn submit(client: &mut SubmissionClient<Channel>, request: SubmitCommandsRequest,
    party: &PartyId, keys: &[&SigningKey]) -> Result<(Reviewed, SubmitCommandsResponse), WalletError>
{
    submit_with(client, request, party, keys, None).await
}

/// [`submit`], with a bearer token on both calls (#317, `--token-file`).
pub async fn submit_with(client: &mut SubmissionClient<Channel>, request: SubmitCommandsRequest,
    party: &PartyId, keys: &[&SigningKey], token: Option<&Bearer>)
    -> Result<(Reviewed, SubmitCommandsResponse), WalletError>
{
    let prepared = client.prepare(Bearer::request(token, request)).await.map_err(WalletError::Refused)?.into_inner();
    let reviewed = review(&prepared)?;
    let execute = execute_request(&reviewed, party, keys)?;
    let response = client.execute(Bearer::request(token, execute)).await.map_err(WalletError::Refused)?.into_inner();
    Ok((reviewed, response))
}

/// A prepared unassignment the wallet has checked (K13). Its root hash is
/// recomputed from the envelope, which is what the recipients receive.
#[derive(Debug)]
pub struct ReviewedReassign {
    pub domain: DomainId,
    pub root_hash: Hash,
    pub envelope: ReassignmentEnvelope,
}

/// Decode a `PrepareReassign` answer and recompute its root hash. The domain must be the
/// unassignment's source, since that is where it is ordered and where its signature binds.
pub fn review_reassign(response: &PrepareReassignResponse) -> Result<ReviewedReassign, WalletError> {
    let domain = DomainId::new(&response.domain)
        .map_err(|e| WalletError::Malformed(format!("domain: {e}")))?;
    let claimed = Hash(response.root_hash.as_slice().try_into().map_err(|_| WalletError::Malformed(
        format!("root_hash must be 32 bytes, got {}", response.root_hash.len())))?);
    let envelope = altcanton_proto::confirmation::decode_reassignment_envelope_bytes(&response.envelope)
        .map_err(|e| WalletError::Malformed(format!("{e:?}")))?;
    if !envelope.view.is_unassign() || envelope.view.source != domain {
        return Err(WalletError::Malformed(format!(
            "not an unassignment ordered on its source {domain}")));
    }
    let recomputed = root_hash_of(&envelope);
    if recomputed != claimed {
        return Err(WalletError::RootMismatch { claimed, recomputed });
    }
    Ok(ReviewedReassign { domain, root_hash: recomputed, envelope })
}

/// The `ExecuteReassign` call for a reviewed unassignment, signed by each of `party`'s own
/// `keys` (#306 A4b).
pub fn execute_reassign_request(reviewed: &ReviewedReassign, party: &PartyId, keys: &[&SigningKey])
    -> Result<ExecuteRequest, WalletError>
{
    if reviewed.envelope.submitter != *party {
        return Err(WalletError::NotSubmitter(party.clone()));
    }
    Ok(ExecuteRequest {
        root_hash: reviewed.root_hash.0.to_vec(),
        domain: reviewed.domain.as_str().to_string(),
        party_signatures: signatures(&reviewed.domain, &reviewed.root_hash, party, keys),
        // Empty: the participant takes the token's user (#317, D7).
        user_id: String::new(),
    })
}

/// `PrepareReassign`, review, sign and `ExecuteReassign`: one external party's reassignment.
pub async fn reassign(client: &mut SubmissionClient<Channel>, request: ReassignRequest,
    party: &PartyId, keys: &[&SigningKey]) -> Result<(ReviewedReassign, ReassignResponse), WalletError>
{
    reassign_with(client, request, party, keys, None).await
}

/// [`reassign`], with a bearer token on both calls (#317, `--token-file`).
pub async fn reassign_with(client: &mut SubmissionClient<Channel>, request: ReassignRequest,
    party: &PartyId, keys: &[&SigningKey], token: Option<&Bearer>)
    -> Result<(ReviewedReassign, ReassignResponse), WalletError>
{
    let prepared = client.prepare_reassign(Bearer::request(token, request)).await
        .map_err(WalletError::Refused)?.into_inner();
    let reviewed = review_reassign(&prepared)?;
    let execute = execute_reassign_request(&reviewed, party, keys)?;
    let response = client.execute_reassign(Bearer::request(token, execute)).await
        .map_err(WalletError::Refused)?.into_inner();
    Ok((reviewed, response))
}

/// An external party's onboarding the wallet has checked (#315 R14): its key set, then its hosting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewedOnboarding {
    pub party: PartyId,
    pub domain: DomainId,
    /// The participant that will host the party, with `Confirmation`.
    pub host: String,
    pub transactions: [TopologyTransaction; 2],
}

/// Decode a `GenerateExternalPartyTopology` answer and check it is exactly the onboarding of
/// `name` with `key`: the key set holds that key alone, the hosting names one participant with
/// `Confirmation` at threshold 1, the party id is `name::fingerprint(key)`, the domain is the one
/// asked for when one was, and every hash is the signing hash the wallet recomputes.
pub fn review_onboarding(response: &GenerateExternalPartyTopologyResponse, asked_domain: &str, name: &str,
    key: &altcanton_model::PublicKey) -> Result<ReviewedOnboarding, WalletError>
{
    let bad = |m: String| Err(WalletError::BadOnboarding(m));
    let domain = DomainId::new(&response.domain).map_err(|e| WalletError::Malformed(format!("domain: {e}")))?;
    if !asked_domain.is_empty() && asked_domain != domain.as_str() {
        return bad(format!("asked for domain {asked_domain}, and the topology is for {domain}"));
    }
    let party = PartyId::with_fingerprint(name, key);
    if response.party_id != party.0 {
        return bad(format!("the party is {}, and {name} with this key is {}", response.party_id, party.0));
    }
    let txs = response.topology_transactions.iter().map(|b| {
        let s = altcanton_proto::topology::decode_topology_transaction_bytes(b)
            .map_err(|e| WalletError::Malformed(format!("{e:?}")))?;
        if s.signature.is_some() || !s.co_signatures.is_empty() {
            return Err(WalletError::BadOnboarding("a generated transaction carries a signature".into()));
        }
        Ok(s.tx)
    }).collect::<Result<Vec<_>, _>>()?;
    let [keys, hosting]: [TopologyTransaction; 2] = txs.try_into()
        .map_err(|t: Vec<_>| WalletError::BadOnboarding(format!("{} transactions, and an onboarding is two", t.len())))?;
    let want_keys = Mapping::PartyKey { party: party.clone(), keys: PartyKeys::single(key.clone()) };
    if keys.op != Op::Replace || keys.mapping != want_keys {
        return bad(format!("the first transaction is not this key alone for {}: {keys:?}", party.0));
    }
    let host = match &hosting.mapping {
        Mapping::Hosting { party: p, threshold: 1, hosts } if *p == party && hosting.op == Op::Replace
            && hosts.len() == 1 && hosts.values().all(|p| *p == Permission::Confirmation) =>
            hosts.keys().next().cloned().unwrap_or_default(),
        _ => return bad(format!("the second transaction is not one Confirmation host for {}: {hosting:?}", party.0)),
    };
    let transactions = [keys, hosting];
    if response.hashes.len() != 2 {
        return bad(format!("{} hashes for two transactions", response.hashes.len()));
    }
    for (tx, claimed) in transactions.iter().zip(&response.hashes) {
        let recomputed = altcanton_validation::topology::signing_hash(&domain, tx);
        if claimed.as_slice() != recomputed.0.as_slice() {
            return bad(format!("the hash given for {:?} is not its signing hash on {domain}", tx.mapping.key()));
        }
    }
    Ok(ReviewedOnboarding { party, domain, host, transactions })
}

/// The `AllocateExternalParty` call for a reviewed onboarding, both transactions signed by `key`.
pub fn allocate_request(reviewed: &ReviewedOnboarding, key: &SigningKey) -> AllocateExternalPartyRequest {
    AllocateExternalPartyRequest {
        domain: reviewed.domain.as_str().to_string(),
        onboarding_transactions: reviewed.transactions.iter().map(|tx| SignedTransaction {
            transaction: altcanton_proto::topology::encode_topology_transaction_bytes(
                &altcanton_validation::topology::unsigned(tx.clone())),
            signatures: vec![altcanton_proto::crypto::encode_signature(
                &altcanton_validation::topology::co_sign(key, &reviewed.domain, tx))],
        }).collect(),
    }
}

/// `GenerateExternalPartyTopology`, review, sign and `AllocateExternalParty`: onboard `name` with
/// `key` on the participant behind `client`, on `domain` (empty: its one domain). The hosting
/// must name the participant `client` reaches, as its `GetParticipantId` answers, so a
/// participant cannot have the party sign a hosting on another member.
pub async fn allocate(client: &mut PartyManagementServiceClient<Channel>, domain: &str, name: &str,
    key: &SigningKey, token: Option<&Bearer>) -> Result<(ReviewedOnboarding, AllocateExternalPartyResponse), WalletError>
{
    let participant = client.get_participant_id(Bearer::request(token, altcanton_proto::admin::GetParticipantIdRequest {}))
        .await.map_err(WalletError::Refused)?.into_inner().participant_id;
    let generated = client.generate_external_party_topology(Bearer::request(token, GenerateExternalPartyTopologyRequest {
        domain: domain.to_string(), party_hint: name.to_string(),
        public_key: Some(altcanton_proto::crypto::encode_key(key.public_key())) }))
        .await.map_err(WalletError::Refused)?.into_inner();
    let reviewed = review_onboarding(&generated, domain, name, key.public_key())?;
    if reviewed.host != participant {
        return Err(WalletError::BadOnboarding(format!(
            "the hosting names {}, and the participant asked is {participant}", reviewed.host)));
    }
    let response = client.allocate_external_party(Bearer::request(token, allocate_request(&reviewed, key)))
        .await.map_err(WalletError::Refused)?.into_inner();
    Ok((reviewed, response))
}

#[cfg(test)]
mod tests {
    use super::*;
    use altcanton_model::transaction::{Fetch, InterfaceRef};
    use altcanton_model::{fm, CodeRef, ContractId, NonEmpty, PackageId, Seed};
    use altcanton_validation::view::{CoreAction, CoreExercise};

    /// A signer must tell a template choice from an interface choice of the same name, and
    /// see which interface build runs it (#264, I6).
    #[test]
    fn the_summary_names_an_actions_interface_and_its_build() {
        let iface = |name: &str, b: u8| Some(InterfaceRef { code_ref: CodeRef::new("asset", name),
            package: PackageId([b; 32]) });
        let alice = || NonEmpty::one(PartyId("alice".into()));
        let exercise = |interface| CoreKind::Exercise(CoreExercise { target: ContractId("t".into()),
            choice: "Give".into(), actors: alice(), choice_observers: vec![], argument: fm!{},
            consuming: true, interface });
        let core = [exercise(iface("Asset", 0xaa)), exercise(None),
            CoreKind::Fetch(Fetch { target: ContractId("t".into()), actors: alice(), interface: iface("Holding", 0xbb) })]
            .into_iter().map(|kind| CoreAction { node_seed: Seed::ZERO, parent: None, kind }).collect();
        let reviewed = Reviewed { domain: DomainId::default_domain(), root_hash: Hash([0; 32]), submitters: vec![],
            ledger_time: 0, views: vec![View { core, inputs: vec![], informees: vec![], threshold: 1, subviews: vec![] }] };
        assert_eq!(summary(&reviewed), [
            format!("exercise Give on t through asset:Asset (build {})", "aa".repeat(32)),
            "exercise Give on t".to_string(),
            format!("fetch t through asset:Holding (build {})", "bb".repeat(32)),
        ]);
    }

    /// #315 R14: the wallet signs only the onboarding it asked for. A participant that swaps the
    /// key, the name, the domain, the permission or a hash gets no signature.
    #[test]
    fn a_wallet_refuses_an_onboarding_it_did_not_ask_for() {
        use altcanton_model::topology::{Mapping, Op, PartyKeys, Permission, TopologyTransaction};
        use altcanton_validation::topology::{signing_hash, unsigned};
        let key = altcanton_validation::testing::member_key("carol's wallet");
        let other = altcanton_validation::testing::member_key("mallory");
        let dom = DomainId::default_domain();
        let carol = PartyId::with_fingerprint("carol", key.public_key());
        let txs = |party: &PartyId, k: &SigningKey, permission| [
            TopologyTransaction { op: Op::Replace, serial: 1,
                mapping: Mapping::PartyKey { party: party.clone(), keys: PartyKeys::single(k.public_key().clone()) } },
            TopologyTransaction { op: Op::Replace, serial: 1, mapping: Mapping::Hosting { party: party.clone(),
                threshold: 1, hosts: [("p1".to_string(), permission)].into() } },
        ];
        let response = |party: &PartyId, txs: &[TopologyTransaction; 2], domain: &DomainId| GenerateExternalPartyTopologyResponse {
            party_id: party.0.clone(), public_key_fingerprint: String::new(),
            topology_transactions: txs.iter().map(|t| altcanton_proto::topology::encode_topology_transaction_bytes(&unsigned(t.clone()))).collect(),
            hashes: txs.iter().map(|t| signing_hash(domain, t).0.to_vec()).collect(),
            domain: domain.as_str().to_string(),
        };
        let good = txs(&carol, &key, Permission::Confirmation);
        let reviewed = review_onboarding(&response(&carol, &good, &dom), "", "carol", key.public_key()).unwrap();
        assert_eq!((reviewed.party.clone(), reviewed.host.as_str()), (carol.clone(), "p1"));
        let request = allocate_request(&reviewed, &key);
        assert_eq!(request.onboarding_transactions.len(), 2);

        let bad = |r: GenerateExternalPartyTopologyResponse, asked: &str, what: &str| {
            let e = review_onboarding(&r, asked, "carol", key.public_key()).unwrap_err();
            assert!(matches!(e, WalletError::BadOnboarding(_) | WalletError::Malformed(_)), "{what}: {e}");
        };
        let mallory = PartyId::with_fingerprint("carol", other.public_key());
        bad(response(&mallory, &txs(&mallory, &other, Permission::Confirmation), &dom), "", "another key");
        bad(response(&carol, &txs(&carol, &key, Permission::Submission), &dom), "", "submission");
        bad(response(&carol, &good, &dom), "elsewhere", "another domain than asked");
        let mut swapped_key = response(&carol, &good, &dom);
        swapped_key.topology_transactions[0] = response(&carol, &txs(&carol, &other, Permission::Confirmation), &dom)
            .topology_transactions[0].clone();
        bad(swapped_key, "", "the key set holds another key");
        let mut wrong_hash = response(&carol, &good, &dom);
        wrong_hash.hashes[1] = vec![0; 32];
        bad(wrong_hash, "", "a hash that is not the signing hash");
        let mut one = response(&carol, &good, &dom);
        one.topology_transactions.pop();
        bad(one, "", "one transaction");
        let mut renamed = response(&carol, &good, &dom);
        renamed.party_id = "dave".into();
        bad(renamed, "", "another party id");
        let with = |f: &dyn Fn(&mut [TopologyTransaction; 2])| { let mut t = good.clone(); f(&mut t); response(&carol, &t, &dom) };
        bad(with(&|t| t[0].op = Op::Remove), "", "a removal of the key set");
        bad(with(&|t| t[1].op = Op::Remove), "", "a removal of the hosting");
        bad(with(&|t| t[1].mapping = Mapping::Hosting { party: carol.clone(), threshold: 1,
            hosts: [("p1".to_string(), Permission::Confirmation), ("p2".to_string(), Permission::Confirmation)].into() }),
            "", "a second host");
        bad(with(&|t| t[1].mapping = Mapping::Hosting { party: carol.clone(), threshold: 2,
            hosts: [("p1".to_string(), Permission::Confirmation)].into() }), "", "threshold 2");
        let mut presigned = response(&carol, &good, &dom);
        let mut s = unsigned(good[0].clone());
        s.co_signatures.push(altcanton_validation::topology::co_sign(&other, &dom, &good[0]));
        presigned.topology_transactions[0] = altcanton_proto::topology::encode_topology_transaction_bytes(&s);
        bad(presigned, "", "a generated transaction that carries a signature");
        let mut one_hash = response(&carol, &good, &dom);
        one_hash.hashes.pop();
        bad(one_hash, "", "one hash for two transactions");
    }
}
