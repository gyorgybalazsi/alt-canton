#![forbid(unsafe_code)]
#![cfg_attr(not(test), no_std)]
use altcanton_contract::prelude::*;

pub trait Holder { fn owner(this: &Self) -> &Party; }
#[template(signatory(issuer), observer(owner))]
pub struct Cash { pub issuer: Party, pub owner: Party }
impl Holder for Cash { fn owner(this: &Self) -> &Party { &this.issuer } }
altcanton_contract::guest! { module: "proto426", version: "1.0.0", templates: [Cash], choices: [], }
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_generated_inherent_function_wins_over_the_authors_trait_method() {
        let c = Cash { issuer: PartyId("bank".into()), owner: PartyId("alice".into()) };
        assert_eq!(c.observers(), vec![PartyId("alice".into())]);
        assert_eq!(Cash::owner(&c), &PartyId("alice".into()));
        assert_eq!(<Cash as Holder>::owner(&c), &PartyId("bank".into()));
    }
}
