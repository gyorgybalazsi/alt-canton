use altcanton_execution::host::ComponentRegistry;
use altcanton_execution::interp::{party_list_export, ExErr, InterpCtx, PartyExport};
use altcanton_execution::builder::PartialTx;
use altcanton_execution::reader::{ContractReader, ReadError, ResolvedContract};
use altcanton_model::{CodeRef, ContractId, PartyId};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

struct NoReader;
impl ContractReader for NoReader {
    fn resolve(&self, _: &ContractId) -> Result<ResolvedContract, ReadError> { Err(ReadError::NotFound) }
}

#[test]
fn impure_signatories_traps() {
    let reg = ComponentRegistry::new(vec![("probes".into(), "tests/fixtures/probes.wasm".into())]).unwrap();
    let ctx = InterpCtx {
        registry: Rc::new(reg), reader: Rc::new(NoReader),
        builder: Rc::new(RefCell::new(PartialTx::new(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO))),
        depth: Rc::new(Cell::new(0)),
    };
    let args = serde_json::to_vec(&serde_json::json!({"owner":"alice","seq":0})).unwrap();
    let r = party_list_export(&ctx, &CodeRef::new("probes", "Naughty"), PartyExport::Signatories, &args, "", &[]);
    assert!(matches!(r, Err(ExErr::Trap(_))), "impure metadata must trap");
}
