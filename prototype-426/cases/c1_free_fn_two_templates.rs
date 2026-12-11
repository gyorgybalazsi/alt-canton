#![forbid(unsafe_code)]
#![cfg_attr(not(test), no_std)]
use altcanton_contract::prelude::*;

#[template(signatory(issuer), observer(owner))]
pub struct Cash { pub issuer: Party, pub owner: Party }
#[template(signatory(organizer, owner))]
pub struct TicketAgreement { pub organizer: Party, pub owner: Party }
// What a free-function shape would emit, by hand:
pub fn owner(this: &Cash) -> &Party { &this.owner }
pub fn owner(this: &TicketAgreement) -> &Party { &this.owner }
altcanton_contract::guest! { module: "proto426", version: "1.0.0", templates: [Cash, TicketAgreement], choices: [], }
