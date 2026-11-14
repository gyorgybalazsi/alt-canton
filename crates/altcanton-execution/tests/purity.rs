use altcanton_execution::host::ComponentRegistry;
use altcanton_execution::interp::{party_list_export, ExErr, InterpCtx, PartyExport};
use altcanton_execution::builder::PartialTx;
use altcanton_execution::reader::{ContractReader, ReadError, ResolvedContract};
use altcanton_model::{CodeRef, ContractId, PartyId};
use std::sync::Mutex;
use std::sync::atomic::AtomicU32;
use std::sync::Arc;

struct NoReader;
#[async_trait::async_trait]
impl ContractReader for NoReader {
    async fn resolve(&self, _: &ContractId) -> Result<ResolvedContract, ReadError> { Err(ReadError::NotFound) }
}

#[tokio::test]
async fn impure_signatories_traps() {
    let reg = ComponentRegistry::new(vec![("probes".into(), "tests/fixtures/probes.wasm".into())]).unwrap();
    let ctx = InterpCtx {
        registry: Arc::new(reg), reader: Arc::new(NoReader),
        builder: Arc::new(Mutex::new(PartialTx::new(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO))),
        depth: Arc::new(AtomicU32::new(0)),
    };
    let args = altcanton_model::fm!{"owner" => "alice", "seq" => 0i64};
    let r = party_list_export(&ctx, &CodeRef::new("probes", "Naughty"), PartyExport::Signatories, &args, "", &Default::default()).await;
    assert!(matches!(r, Err(ExErr::Trap(_))), "impure metadata must trap");
}
