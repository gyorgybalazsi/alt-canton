//! Piece 5-3, K5: an external party's wallet. Its key never reaches a participant.
//!
//! The participant's `Prepare` interprets and decomposes, keeps the request, and answers with
//! the root hash, the domain, the submitters, the ledger time and the root views. The wallet
//! decodes the views, **recomputes the root hash from them** and the ledger time, signs `party_hash(domain, root_hash)` with the party's
//! own keys, as many as its key set's threshold (#306 A4b), and sends `Execute`. A participant that answered with a root hash its views do not
//! produce gets no signature.
//!
//! **The wallet trusts the views to the extent that it recomputes the root hash from them** (the
//! piece 5 design, section 11). It does not re-interpret the commands, so it cannot tell whether
//! those views are what the commands produce.

use altcanton_model::{DomainId, PartyId};
use altcanton_proto::confirmation::{decode_full_view, encode_party_signature};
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
}

impl std::fmt::Display for WalletError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WalletError::Malformed(why) => write!(f, "the prepared request does not decode: {why}"),
            WalletError::RootMismatch { claimed, recomputed } => write!(f,
                "the participant claims root hash {claimed}, and its views produce {recomputed}"),
            WalletError::NotSubmitter(p) => write!(f, "{} is not a submitter of this request", p.0),
            WalletError::Refused(s) => write!(f, "the participant refused: {:?}: {}", s.code(), s.message()),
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
    })
}

/// Each key's signature over the party hash, under `party`.
fn signatures(domain: &DomainId, root_hash: &Hash, party: &PartyId, keys: &[&SigningKey])
    -> Vec<altcanton_proto::confirmation_proto::PartySignature>
{
    let hash = party_hash(domain, root_hash);
    keys.iter().map(|k| encode_party_signature(party, &sign(k, &hash))).collect()
}

/// One line per root action, for a person deciding whether to sign.
pub fn summary(reviewed: &Reviewed) -> Vec<String> {
    fn line(v: &View, depth: usize, out: &mut Vec<String>) {
        for c in &v.core {
            let what = match &c.kind {
                CoreKind::Create(cr) => format!("create {}:{} as {}", cr.code_ref.module, cr.code_ref.name,
                    cr.contract_id.0),
                CoreKind::Exercise(ex) => format!("exercise {}{} on {}",
                    if ex.consuming { "" } else { "non-consuming " }, ex.choice, ex.target.0),
                CoreKind::Fetch(f) => format!("fetch {}", f.target.0),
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
    let prepared = client.prepare(request).await.map_err(WalletError::Refused)?.into_inner();
    let reviewed = review(&prepared)?;
    let execute = execute_request(&reviewed, party, keys)?;
    let response = client.execute(execute).await.map_err(WalletError::Refused)?.into_inner();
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
    })
}

/// `PrepareReassign`, review, sign and `ExecuteReassign`: one external party's reassignment.
pub async fn reassign(client: &mut SubmissionClient<Channel>, request: ReassignRequest,
    party: &PartyId, keys: &[&SigningKey]) -> Result<(ReviewedReassign, ReassignResponse), WalletError>
{
    let prepared = client.prepare_reassign(request).await.map_err(WalletError::Refused)?.into_inner();
    let reviewed = review_reassign(&prepared)?;
    let execute = execute_reassign_request(&reviewed, party, keys)?;
    let response = client.execute_reassign(execute).await.map_err(WalletError::Refused)?.into_inner();
    Ok((reviewed, response))
}
