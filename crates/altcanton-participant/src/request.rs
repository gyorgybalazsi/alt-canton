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
use altcanton_model::{ContractId, PartyId};
use altcanton_store::Neo4jStore;
use altcanton_validation::{ContractIndex, InputContract, StoreError};
use std::collections::BTreeSet;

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
}

impl std::fmt::Display for IndexError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IndexError::Store(e) => write!(f, "{e}"),
            IndexError::Missing(id) => {
                write!(f, "this participant's store holds no contract {}", id.0)
            }
        }
    }
}

impl std::error::Error for IndexError {}

/// §19 point 19. Every target this transaction exercises or fetches, and does
/// not itself create, read from this participant's own store.
///
/// **`require_inputs` is the backstop, not the guard.** It catches a target
/// this function left out, and it can only do that because this function
/// leaves one out rather than inserting an empty entry.
pub async fn contract_index(
    store: &Neo4jStore,
    tx: &Transaction,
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
        let row = store
            .resolve_contract(target)
            .await
            .map_err(IndexError::Store)?
            .ok_or_else(|| IndexError::Missing(target.clone()))?;
        index.insert(InputContract {
            contract_id: target.clone(),
            code_ref: row.code_ref,
            signatories: row.signatories.into_iter().map(PartyId).collect(),
            observers: row.observers.into_iter().map(PartyId).collect(),
            arguments: row.arguments,
        });
    }
    Ok(index)
}
