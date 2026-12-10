//! §8's third and fourth steps: what a submitter builds before it submits.
//!
//! Two halves. `contract_index` reads each input contract from this
//! participant's own store, which is what `decompose` needs and what nothing
//! in production built before (§19 point 19). `confirmation_request` turns the
//! views into one envelope per recipient participant plus the informee tree,
//! addressed to the mediator (§8's fourth step).
//!
//! Neither half talks to the sequencer. `submission.rs` does that, so both
//! halves are testable without tonic.

use altcanton_model::transaction::{Action, Transaction};
use altcanton_model::{ContractId, DomainId, PartyId, Topology};
use altcanton_proto::confirmation::{encode_informee_tree_bytes, encode_view_envelope_bytes};
use altcanton_proto::Envelope;
use altcanton_store::SurrealStore;
use altcanton_validation::signature::{request_hash, sign, Signature};
use altcanton_validation::topology::SigningKey;
use altcanton_validation::{envelope_for, informee_tree, ContractIndex, Hash, InputContract,
    StoreError, View, ViewEnvelope};
use crate::disclosure::Disclosures;
use std::collections::{BTreeMap, BTreeSet};

/// Why a submitter cannot build its index.
///
/// **`Missing` is a fault and not an absent entry.** `ContractIndex`'s own
/// `LedgerStore` arm answers `Ok` with an empty signatory list for an id it
/// does not hold, and nothing downstream errors. So a submitter that inserted
/// nothing for a missing row would build a view that omits that contract's
/// stakeholders, `action_roles` would record no informee for it, and the view
/// would address nobody on that contract's behalf. §9's checks run at the
/// recipient, and a recipient never receives the envelope it was left out of.
#[derive(Debug)]
pub enum IndexError {
    Store(StoreError),
    Missing(ContractId),
    /// Piece 2c. The contract is being reassigned to the named domain.
    InTransit(ContractId, DomainId),
    /// #316 (D7). A disclosed contract this store holds on another domain than the one the
    /// disclosure names: usually an honest but stale disclosure, read before the contract moved.
    Stale { id: ContractId, disclosed: DomainId, held: Option<DomainId> },
}

impl std::fmt::Display for IndexError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IndexError::Store(e) => write!(f, "{e}"),
            IndexError::Missing(id) => {
                write!(f, "this participant's store holds no contract {}", id.0)
            }
            IndexError::InTransit(id, to) => {
                write!(f, "contract {} is being reassigned to domain {to}", id.0)
            }
            IndexError::Stale { id, disclosed, held } => write!(f,
                "disclosed contract {} names domain {disclosed}, and this participant holds it on {}: \
                 read it again", id.0, held.as_ref().map_or("no domain", |d| d.as_str())),
        }
    }
}

impl std::error::Error for IndexError {}

/// §19 point 19. Every target this transaction exercises or fetches, and does
/// not itself create, read from this participant's own store, or, for one the store
/// does not hold, from the request's disclosed contracts (#316, D6), exactly as
/// Canton's `lookupContractsWithDisclosed` feeds its view builder. Interpretation has
/// already read every target through the disclosed reader, which answers only an
/// authentic copy, so a disclosed copy here is one whose id derives from its contents.
///
/// **`require_inputs` is the backstop, not the guard.** It catches a target
/// this function left out, and it can only do that because this function
/// leaves one out rather than inserting an empty entry.
pub async fn contract_index(
    store: &SurrealStore,
    tx: &Transaction,
    disclosed: &Disclosures,
) -> Result<ContractIndex, IndexError> {
    let created: BTreeSet<String> = tx
        .preorder()
        .iter()
        .filter_map(|(_, a)| match a {
            Action::Create(c) => Some(c.contract_id.0.clone()),
            _ => None,
        })
        .collect();
    let mut index = ContractIndex::new();
    // One row per target, however many actions name it.
    let mut read: BTreeSet<String> = BTreeSet::new();
    for (_, a) in tx.preorder() {
        let target = match a {
            Action::Exercise(ex) => &ex.target,
            Action::Fetch(f) => &f.target,
            Action::Create(_) => continue,
        };
        // A target this transaction creates reaches `decompose` through the
        // tree. The store has never heard of it, so reading it would fail.
        if created.contains(&target.0) || !read.insert(target.0.clone()) {
            continue;
        }
        let Some(row) = store.resolve_contract(target).await.map_err(IndexError::Store)? else {
            let d = disclosed.get(target).ok_or_else(|| IndexError::Missing(target.clone()))?;
            // Interpretation read every target through the disclosed reader, which answers no
            // copy that fails authentication, so a copy here is authentic. A later read path that
            // skips the reader would break that, and this says so in a debug build.
            debug_assert!(d.authentic, "contract {} reached the index unauthenticated", target.0);
            index.insert(d.contract.clone());
            continue;
        };
        index.insert(InputContract { salt: row.salt, created_at: row.created_at, package: row.package,
            contract_id: target.clone(),
            code_ref: row.code_ref,
            signatories: row.signatories.into_iter().map(PartyId).collect(),
            observers: row.observers.into_iter().map(PartyId).collect(),
            arguments: row.arguments,
        });
    }
    Ok(index)
}

/// Piece 2a's routing input: the domain this participant's store records for
/// every target the transaction exercises or fetches and does not itself
/// create. `None` for a target the store holds with no domain, which the
/// routing rule refuses.
///
/// **A disclosed contract the store does not hold is left out** (#316, D7), as Canton's
/// `ContractsSynchronizerData` leaves disclosed contracts out: nothing here knows where it
/// is, so the router never tries to move it. One the store holds is routed by its stored
/// domain, and a disclosure that names another domain is refused as [`IndexError::Stale`].
///
/// **A second read of each target, beside `contract_index`'s.** The row
/// `resolve_contract` returns carries no domain, and widening it would move
/// every interpreter read for one caller.
pub async fn input_domains(
    store: &SurrealStore,
    tx: &Transaction,
    disclosed: &Disclosures,
) -> Result<BTreeMap<ContractId, Option<DomainId>>, IndexError> {
    let created: BTreeSet<&ContractId> = tx
        .preorder()
        .into_iter()
        .filter_map(|(_, a)| match a {
            Action::Create(c) => Some(&c.contract_id),
            _ => None,
        })
        .collect();
    let mut domains = BTreeMap::new();
    for (_, a) in tx.preorder() {
        let target = match a {
            Action::Exercise(ex) => &ex.target,
            Action::Fetch(f) => &f.target,
            Action::Create(_) => continue,
        };
        if created.contains(target) || domains.contains_key(target) {
            continue;
        }
        let info = store.contract_info_async(target).await.map_err(IndexError::Store)?;
        if info.status == altcanton_validation::ContractStatus::Unknown {
            if disclosed.get(target).is_some() { continue; }
            return Err(IndexError::Missing(target.clone()));
        }
        // Piece 2c, R10. A contract in transit is usable on neither domain, and
        // every holder would refuse the request. Refused here, before ordering.
        if let altcanton_validation::ContractStatus::ReassignedAway { target: to, .. } = &info.status {
            return Err(IndexError::InTransit(target.clone(), to.clone()));
        }
        if let Some(d) = disclosed.get(target).and_then(|d| d.domain.as_ref())
            && info.domain.as_ref() != Some(d)
        {
            return Err(IndexError::Stale { id: target.clone(), disclosed: d.clone(), held: info.domain });
        }
        domains.insert(target.clone(), info.domain);
    }
    Ok(domains)
}

/// Piece 4, N6. One nullifier per contract the transaction consumes, which the
/// submitter declares beside its batch so the ordering authority can refuse a
/// second request on the same contract.
///
/// **The counter is the one this store holds**, which is what a holder's
/// coverage check recomputes. A target this transaction creates is skipped: no
/// store holds it, so no holder checks it, and nothing else can consume it
/// before this request is ordered. A contract consumed twice is declared once,
/// and check 4 rejects the transaction at every holder.
pub async fn consumed_nullifiers(
    store: &SurrealStore,
    tx: &Transaction,
    domain: &DomainId,
) -> Result<Vec<Hash>, IndexError> {
    nullifiers_of(store, &consumed_inputs(tx), domain, &BTreeMap::new()).await
}

/// Every input contract of `tx`: each target it exercises or fetches and does not
/// itself create, once. The used disclosed contracts are the disclosed ones among
/// these (#316, D6 and D7), as Canton's `processedDisclosedContracts` keeps only the
/// transaction's inputs.
pub fn input_ids(tx: &Transaction) -> BTreeSet<ContractId> {
    let created: BTreeSet<&ContractId> = tx.preorder().into_iter()
        .filter_map(|(_, a)| match a { Action::Create(c) => Some(&c.contract_id), _ => None })
        .collect();
    tx.preorder().into_iter().filter_map(|(_, a)| match a {
        Action::Exercise(ex) => Some(&ex.target),
        Action::Fetch(f) => Some(&f.target),
        Action::Create(_) => None,
    }).filter(|t| !created.contains(t)).cloned().collect()
}

/// The input contracts `tx` consumes, each once, in the order it first
/// consumes them. A target `tx` itself creates is not an input.
pub fn consumed_inputs(tx: &Transaction) -> Vec<ContractId> {
    let created: BTreeSet<&ContractId> = tx
        .preorder()
        .into_iter()
        .filter_map(|(_, a)| match a {
            Action::Create(c) => Some(&c.contract_id),
            _ => None,
        })
        .collect();
    let mut seen: BTreeSet<&ContractId> = BTreeSet::new();
    let mut out = Vec::new();
    for (_, a) in tx.preorder() {
        let Action::Exercise(ex) = a else { continue };
        if !ex.consuming || created.contains(&ex.target) || !seen.insert(&ex.target) {
            continue;
        }
        out.push(ex.target.clone());
    }
    out
}

/// One nullifier per contract in `consumed`, on `domain` at the counter this
/// store holds now. **Read when the request is ordered**, after the router's
/// moves: a move changes both the domain and the counter.
///
/// **A contract this store does not hold takes its counter from `disclosed`**
/// (#316, D8), 0 when absent. Ours, not Canton's, which has no nullifiers. A wrong
/// counter needs no check here: every holder's coverage check (N7) recomputes the
/// nullifier from its own counter and refuses the request as `undeclared_consumption`.
pub async fn nullifiers_of(
    store: &SurrealStore,
    consumed: &[ContractId],
    domain: &DomainId,
    disclosed: &BTreeMap<ContractId, u64>,
) -> Result<Vec<Hash>, IndexError> {
    let mut out = Vec::with_capacity(consumed.len());
    for id in consumed {
        let info = store.contract_info_async(id).await.map_err(IndexError::Store)?;
        let counter = if info.status == altcanton_validation::ContractStatus::Unknown {
            disclosed.get(id).copied().unwrap_or(0)
        } else {
            info.counter
        };
        out.push(altcanton_validation::nullifier(domain, id, counter));
    }
    Ok(out)
}

/// Why a submitter cannot address its request.
///
/// One variant, and it is §8's fourth step: **every informee must resolve,
/// plain as well as confirming.** §10 checks the confirming ones alone, so a
/// plain informee the map cannot place would receive nothing while the
/// transaction committed, and no check anywhere would notice.
#[derive(Debug)]
pub enum RequestError {
    Unplaceable(PartyId),
}

impl std::fmt::Display for RequestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RequestError::Unplaceable(p) => write!(
                f,
                "the domain's topology places no participant for informee {}",
                p.0
            ),
        }
    }
}

impl std::error::Error for RequestError {}

/// §8's fourth step. The informee tree addressed to the mediator, then one
/// view envelope per recipient participant. Returns the transaction's root
/// hash beside the batch, because the caller waits on that hash.
///
/// **The mediator's envelope is addressed and never broadcast.**
/// `mediator::handle_payload` acts only on an envelope naming the mediator, so
/// a broadcast tree would be read by nobody.
///
/// **Topology is read at `seq`**, which a submitter passes as its applied head
/// (`topology::LATEST`): the sequencer has not assigned this request a sequence
/// yet. The request is judged at its own, so a stale read is a race the
/// mediator settles (the topology ledger design, section 5).
///
/// **One signature covers the whole request** (piece 5-2, K9): `signer`, this
/// node's member key on `domain`, signs the root hash, which covers every view
/// and the submitters, and the tree and every envelope carry that signature.
#[allow(clippy::too_many_arguments)]
pub fn confirmation_request(
    views: &[View],
    submitters: &[PartyId],
    ledger_time: i64,
    topo: &Topology,
    seq: u64,
    mediator: &str,
    domain: &DomainId,
    signer: &SigningKey,
) -> Result<(Hash, Vec<Envelope>), RequestError> {
    confirmation_request_signed(views, submitters, ledger_time, topo, seq, mediator, domain, signer, &[])
}

/// [`confirmation_request`], with every external submitter's own signature
/// (piece 5-3, K4) on each view envelope. The informee tree carries none:
/// the mediator holds only the submitters' hash, so it could check none.
#[allow(clippy::too_many_arguments)]
pub fn confirmation_request_signed(
    views: &[View],
    submitters: &[PartyId],
    ledger_time: i64,
    topo: &Topology,
    seq: u64,
    mediator: &str,
    domain: &DomainId,
    signer: &SigningKey,
    party_signatures: &[(PartyId, Signature)],
) -> Result<(Hash, Vec<Envelope>), RequestError> {
    // The parties each participant hosts, over every view in the transaction.
    // A `BTreeMap` of `BTreeSet`s, so the envelope order is the participants'
    // own order and a test can name it.
    let mut by_participant: BTreeMap<String, BTreeSet<PartyId>> = BTreeMap::new();
    // Piece 6: **every host of a party**, observers included, receives its
    // views, so every co-host holds what the party holds.
    for v in all_views(views) {
        for inf in &v.informees {
            let hosts = topo
                .hosts_of(&inf.party, seq)
                .ok_or_else(|| RequestError::Unplaceable(inf.party.clone()))?;
            for host in hosts.keys() {
                by_participant.entry(host.clone()).or_default().insert(inf.party.clone());
            }
        }
    }

    let mut tree = informee_tree(views, submitters, ledger_time);
    let root_hash = tree.root_hash;
    let request_signature = sign(signer, &request_hash(domain, &root_hash));
    tree.request_signature = request_signature.clone();
    let mut envelopes = vec![Envelope::to(
        vec![mediator.to_string()],
        encode_informee_tree_bytes(&tree),
    )];
    for (participant, parties) in by_participant {
        // §6.5's addressing: the maximal views whose informees meet this
        // participant's parties, each with its own spine. The subviews travel
        // inside them, so no view is sent twice.
        let env = ViewEnvelope { request_signature: request_signature.clone(), party_signatures: party_signatures.to_vec(),
            ..envelope_for(views, submitters, ledger_time, &parties) };
        envelopes.push(Envelope::to(vec![participant], encode_view_envelope_bytes(&env)));
    }
    Ok((root_hash, envelopes))
}

/// Every view of the transaction, parents before their own subviews. The same
/// order `informee_tree` walks, though nothing here depends on the order.
fn all_views(roots: &[View]) -> Vec<&View> {
    fn push<'a>(v: &'a View, out: &mut Vec<&'a View>) {
        out.push(v);
        for s in &v.subviews {
            push(&s.view, out);
        }
    }
    let mut out = Vec::new();
    for v in roots {
        push(v, &mut out);
    }
    out
}
