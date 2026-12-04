//! A guest's panic reaches the host as its message, not as a bare `unreachable`. `guest!` and
//! `panic_handler!` define the guest's panic handler, which passes the message to the host's
//! `abort` import before it traps. `overflow.rs` checks the same path through `guest!`; this file
//! checks it in a pure export, through the hand-written probes guest.

use altcanton_execution::builder::PartialTx;
use altcanton_execution::host::ComponentRegistry;
use altcanton_execution::interp::{party_list_export, ExErr, InterpCtx, PartyExport};
use altcanton_execution::reader::{ContractReader, ReadError, ResolvedContract};
use altcanton_model::{CodeRef, ContractId, PartyId};
use std::sync::{Arc, Mutex};

struct NoReader;
#[async_trait::async_trait]
impl ContractReader for NoReader {
    async fn resolve(&self, _: &ContractId) -> Result<ResolvedContract, ReadError> { Err(ReadError::NotFound) }
}

/// `abort` is allowed in a pure export, so a panic in `signatories` still names itself.
#[tokio::test]
async fn a_panic_in_a_pure_export_reaches_the_host_as_its_message() {
    let reg = ComponentRegistry::new(vec![("probes".into(), "tests/fixtures/probes.wasm".into())]).unwrap();
    let ctx = InterpCtx::new(Arc::new(reg), Arc::new(NoReader),
        Arc::new(Mutex::new(PartialTx::new(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO))));
    let args = altcanton_model::fm!{"owner" => altcanton_model::Value::Party("alice".into())};
    let r = party_list_export(&ctx, &ctx.registry.package_of("probes").unwrap(), &CodeRef::new("probes", "Panics"), PartyExport::Signatories, &args, "", &Default::default()).await;
    let Err(ExErr::Trap(e)) = r else { panic!("expected a trap, got {r:?}") };
    let msg = format!("{e:#}");
    assert!(msg.contains("contract aborted: probe panics on purpose"), "{msg}");
}
