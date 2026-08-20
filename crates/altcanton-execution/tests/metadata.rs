use altcanton_execution::host::ComponentRegistry;
use altcanton_execution::interp::{consuming_of, party_list_export, precond, InterpCtx, PartyExport};
use altcanton_execution::builder::PartialTx;
use altcanton_execution::reader::{ContractReader, ReadError, ResolvedContract};
use altcanton_model::{CodeRef, ContractId, PartyId};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

struct NoReader;
impl ContractReader for NoReader {
    fn resolve(&self, _: &ContractId) -> Result<ResolvedContract, ReadError> { Err(ReadError::NotFound) }
}

fn ctx() -> InterpCtx {
    let reg = ComponentRegistry::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap();
    InterpCtx {
        registry: Rc::new(reg),
        reader: Rc::new(NoReader),
        builder: Rc::new(RefCell::new(PartialTx::new(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO))),
        depth: Rc::new(Cell::new(0)),
    }
}

#[test]
fn computes_signatories_and_consuming() {
    let ctx = ctx();
    let args = serde_json::to_vec(&serde_json::json!({"owner":"alice","count":0})).unwrap();
    let sigs = party_list_export(&ctx, &CodeRef::new("counter", "Counter"), PartyExport::Signatories, &args, "", &[]).unwrap();
    assert_eq!(sigs, vec![PartyId("alice".into())]);
    assert!(consuming_of(&ctx, &CodeRef::new("counter", "Counter"), "Increment").unwrap());
    assert!(precond(&ctx, &CodeRef::new("counter", "Counter"), &args).is_ok());
}

#[test]
fn precond_rejects_negative_count() {
    let ctx = ctx();
    let args = serde_json::to_vec(&serde_json::json!({"owner":"alice","count":-1})).unwrap();
    assert!(matches!(precond(&ctx, &CodeRef::new("counter", "Counter"), &args), Err(altcanton_execution::interp::ExErr::Reject(_))));
}
