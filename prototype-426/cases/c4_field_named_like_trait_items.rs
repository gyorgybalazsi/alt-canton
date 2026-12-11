#![forbid(unsafe_code)]
#![cfg_attr(not(test), no_std)]
use altcanton_contract::prelude::*;

#[template(signatory(issuer), observer(signatories, from_fields))]
pub struct Cash { pub issuer: Party, pub signatories: Vec<Party>, pub from_fields: Option<Party> }
altcanton_contract::guest! { module: "proto426", version: "1.0.0", templates: [Cash], choices: [], }
