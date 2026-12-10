//! Explicit disclosure on the submit side (#316, the design's D3 to D8): the contracts a client
//! attaches to a command, checked on arrival, read by interpretation before the store, and
//! carried into the views, the routing decision and the nullifiers.
//!
//! Canton's counterparts, read 2026-12-08 at `digital-asset/canton` `3694e3f`:
//! `ValidateDisclosedContracts` (the arrival checks), `StoreBackedCommandInterpreter`
//! (`disclosedOrStoreLookup`, `considerDisclosedContractsSynchronizerId`) and the engine's
//! contract authentication on use. Reimplemented, not ported; the departures are named where
//! they occur.

use altcanton_execution::reader::{ContractReader, ReadError, ResolvedContract};
use altcanton_model::{CodeRef, ContractId, DomainId};
use altcanton_proto::participant::DisclosedContract;
use altcanton_validation::InputContract;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use tonic::Status;

/// One disclosed contract, decoded and checked on arrival.
#[derive(Clone, Debug)]
pub struct Disclosed {
    pub contract: InputContract,
    /// The domain the client says the contract sits on (Canton's `synchronizer_id`).
    pub domain: Option<DomainId>,
    /// The reassignment counter the client copied from `ActiveContract` (Q1). Ours: Canton has
    /// no nullifiers. Not authenticated, and it need not be (D8): every holder recomputes the
    /// nullifier from its own counter.
    pub counter: u64,
    /// Whether the contract's id derives from its contents (Q2). Computed on arrival because it
    /// is a hash, and **acted on only when interpretation reads the contract**, as Canton
    /// authenticates on use: a forged blob the commands never read is ignored.
    pub authentic: bool,
}

/// A request's disclosed contracts, by id. Identical repeats are kept once (D4).
#[derive(Clone, Debug, Default)]
pub struct Disclosures(BTreeMap<ContractId, Disclosed>);

impl Disclosures {
    pub fn get(&self, id: &ContractId) -> Option<&Disclosed> { self.0.get(id) }
    pub fn is_empty(&self) -> bool { self.0.is_empty() }

    /// D7, Canton's `considerDisclosedContractsSynchronizerId`: the domain the **used**
    /// disclosed contracts prescribe, `None` when none of them names one. `used` is every
    /// input of the transaction; a disclosed contract outside it changes nothing. The ones
    /// that name a domain must all name one, and it must be `named`, the client's own domain,
    /// when that is set. Both refusals are `INVALID_ARGUMENT`, as Canton's are.
    pub fn prescribed<'a>(&self, used: impl IntoIterator<Item = &'a ContractId>, named: Option<&DomainId>)
        -> Result<Option<DomainId>, Status>
    {
        let mut by_domain: BTreeMap<&DomainId, &ContractId> = BTreeMap::new();
        for id in used {
            if let Some(Disclosed { domain: Some(d), .. }) = self.0.get(id) {
                by_domain.entry(d).or_insert(id);
            }
        }
        let mut domains = by_domain.iter();
        let Some((domain, id)) = domains.next() else { return Ok(None) };
        if let Some((other, other_id)) = domains.next() {
            return Err(Status::invalid_argument(format!(
                "the disclosed contracts the commands use name two domains: {} on {domain} and {} on \
                 {other}", id.0, other_id.0)));
        }
        if let Some(named) = named && named != *domain {
            return Err(Status::invalid_argument(format!(
                "disclosed contract {} names domain {domain}, and the request names domain {named}", id.0)));
        }
        Ok(Some((*domain).clone()))
    }

    /// The reassignment counter a consumed input's nullifier is computed from when this
    /// participant does not hold it (D8): the disclosed one, 0 when the client gave none or
    /// did not disclose the contract.
    pub fn counters(&self, consumed: &[ContractId]) -> BTreeMap<ContractId, u64> {
        consumed.iter().filter_map(|id| self.0.get(id).map(|d| (id.clone(), d.counter))).collect()
    }
}

fn invalid(i: usize, why: impl std::fmt::Display) -> Status {
    Status::invalid_argument(format!("disclosed_contracts[{i}]: {why}"))
}

/// D4, Canton's `ValidateDisclosedContracts`, before anything is interpreted. An empty blob is
/// a missing field; a blob that does not decode, or decodes to another version, is refused; a
/// `contract_id` or `template_id` the client sets must be the blob's; two entries with one id
/// and different blobs are refused, and identical repeats are kept once. Every refusal is
/// `INVALID_ARGUMENT`. A domain that is not a valid name is refused here too; whether this node
/// orders on it is checked only if the contract is used (D7).
///
/// Canton also refuses a creation time of "now" (a contract not yet committed); a blob here is
/// always read from a committed contract's stored creation time, so no such check is needed.
pub fn disclosures_of(list: &[DisclosedContract]) -> Result<Disclosures, Status> {
    let mut out: BTreeMap<ContractId, (Disclosed, &[u8])> = BTreeMap::new();
    for (i, d) in list.iter().enumerate() {
        if d.created_event_blob.is_empty() {
            return Err(invalid(i, "created_event_blob is empty"));
        }
        let contract = altcanton_proto::confirmation::decode_contract_blob(&d.created_event_blob)
            .map_err(|e| invalid(i, format!("created_event_blob does not decode: {e:?}")))?;
        if !d.contract_id.is_empty() && d.contract_id != contract.contract_id.0 {
            return Err(invalid(i, format!("contract_id {} is not the blob's, {}", d.contract_id,
                contract.contract_id.0)));
        }
        if let Some(t) = &d.template_id {
            let claimed = CodeRef::new(&t.module, &t.name);
            if claimed != contract.code_ref {
                return Err(invalid(i, format!("template_id {claimed} is not the blob's, {}", contract.code_ref)));
            }
        }
        // An empty domain is an unset one, as Canton reads an empty `synchronizer_id`, so a
        // client binding that writes `""` for an absent optional string is not refused.
        let domain = d.domain.as_deref().filter(|d| !d.is_empty()).map(DomainId::new).transpose()
            .map_err(|e| invalid(i, format!("domain: {e}")))?;
        if let Some((earlier, blob)) = out.get(&contract.contract_id) {
            if *blob != d.created_event_blob.as_slice() {
                return Err(invalid(i, format!("contract {} is disclosed twice with different contents",
                    contract.contract_id.0)));
            }
            // An identical repeat is dropped, as Canton keeps one. Its domain and counter must
            // agree too, or the two entries say different things about one contract. **Ours**:
            // Canton's entry has no counter, and its check compares the payloads alone.
            if earlier.domain != domain || earlier.counter != d.reassignment_counter.unwrap_or(0) {
                return Err(invalid(i, format!("contract {} is disclosed twice with a different domain or \
                    reassignment counter", contract.contract_id.0)));
            }
            continue;
        }
        let authentic = contract.derived_id() == contract.contract_id;
        out.insert(contract.contract_id.clone(), (Disclosed { contract, domain,
            counter: d.reassignment_counter.unwrap_or(0), authentic }, &d.created_event_blob));
    }
    Ok(Disclosures(out.into_iter().map(|(id, (d, _))| (id, d)).collect()))
}

/// D5's front reader, Canton's `disclosedOrStoreLookup`: interpretation reads a disclosed
/// contract before the store, through `altcanton_execution::reader::Layered`. An id the request
/// does not disclose answers `NotFound`, which falls through to the store.
///
/// **Authentication on use (Q2).** A disclosed contract whose id does not derive from its
/// contents is never answered: the read fails, and the id is kept so the caller refuses the
/// request as `INVALID_ARGUMENT` naming it ([`Self::forged`]), as Canton's engine fails a
/// forged disclosure with `DISCLOSED_CONTRACT_AUTHENTICATION_FAILED`.
pub struct DisclosedReader {
    disclosed: std::sync::Arc<Disclosures>,
    forged: Mutex<BTreeSet<ContractId>>,
}

impl DisclosedReader {
    pub fn new(disclosed: std::sync::Arc<Disclosures>) -> Self {
        Self { disclosed, forged: Mutex::new(BTreeSet::new()) }
    }

    /// The disclosed contracts interpretation read that failed authentication.
    pub fn forged(&self) -> Vec<ContractId> {
        self.forged.lock().expect("not poisoned").iter().cloned().collect()
    }
}

#[async_trait::async_trait]
impl ContractReader for DisclosedReader {
    async fn resolve(&self, id: &ContractId) -> Result<ResolvedContract, ReadError> {
        let Some(d) = self.disclosed.get(id) else { return Err(ReadError::NotFound) };
        if !d.authentic {
            self.forged.lock().expect("not poisoned").insert(id.clone());
            return Err(ReadError::Backend(format!("disclosed contract {} does not authenticate", id.0)));
        }
        let c = &d.contract;
        // `active`: the interpreter does not read the flag, and activeness is the
        // confirmers' to judge, as for any input (D5, D9).
        Ok(ResolvedContract { package: c.package, code_ref: c.code_ref.clone(), arguments: c.arguments.clone(),
            signatories: c.signatories.clone(), observers: c.observers.clone(), salt: c.salt,
            created_at: c.created_at, active: true })
    }
}
