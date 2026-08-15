//! Partial-view helpers for Layer 3 (3b). A participant validates only what it
//! can definitively judge: consistency over contracts it holds (see
//! `check_consistency_tolerant`), and authorization at the ROOT level only.
//! Authority for nested actions accrues down the ancestor chain, which a
//! partial view may not witness, so nested authorization is deferred to 3d.

use crate::error::{Rejection, RejectionReason};
use altcanton_model::transaction::{Action, Transaction};
use altcanton_model::PartyId;
use std::collections::HashSet;

/// Each root action's direct required authorizers must be a subset of the
/// transaction's submitters (Create -> signatories; Exercise/Fetch -> actors).
pub fn check_root_authorization(tx: &Transaction) -> Result<(), Rejection> {
    let submitters: HashSet<&PartyId> = tx.submitters.iter().collect();
    for root in &tx.roots {
        let (needed, what): (&[PartyId], &str) = match root {
            Action::Create(c) => (&c.signatories, "signatory"),
            Action::Exercise(e) => (&e.actors, "actor"),
            Action::Fetch(f) => (&f.actors, "actor"),
        };
        for p in needed {
            if !submitters.contains(p) {
                return Err(Rejection {
                    reason: RejectionReason::Unauthorized(format!(
                        "root {} {} not authorized by submitters",
                        what, p.0
                    )),
                });
            }
        }
    }
    Ok(())
}
