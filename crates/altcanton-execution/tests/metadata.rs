use altcanton_execution::host::ComponentRegistry;
use altcanton_execution::interp::{consuming_of, party_list_export, precond, InterpCtx, PartyExport};
use altcanton_execution::builder::PartialTx;
use altcanton_execution::reader::{ContractReader, ReadError, ResolvedContract};
use altcanton_model::{CodeRef, ContractId, PartyId};
use std::sync::Mutex;
use std::sync::Arc;

struct NoReader;
#[async_trait::async_trait]
impl ContractReader for NoReader {
    async fn resolve(&self, _: &ContractId) -> Result<ResolvedContract, ReadError> { Err(ReadError::NotFound) }
}

fn ctx() -> InterpCtx {
    let reg = ComponentRegistry::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap();
    InterpCtx::new(Arc::new(reg), Arc::new(NoReader),
        Arc::new(Mutex::new(PartialTx::new(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO))))
}

fn pkg(ctx: &InterpCtx) -> altcanton_model::PackageId { ctx.registry.package_of("counter").unwrap() }

#[tokio::test]
async fn computes_signatories_and_consuming() {
    let ctx = ctx();
    let args = altcanton_model::fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => 0i64};
    let sigs = party_list_export(&ctx, &pkg(&ctx), &CodeRef::new("counter", "Counter"), PartyExport::Signatories, &args, "", &Default::default()).await.unwrap();
    assert_eq!(sigs, vec![PartyId("alice".into())]);
    assert!(consuming_of(&ctx, &pkg(&ctx), &CodeRef::new("counter", "Counter"), "Increment").await.unwrap());
    assert!(precond(&ctx, &pkg(&ctx), &CodeRef::new("counter", "Counter"), &args).await.is_ok());
}

#[tokio::test]
async fn precond_rejects_negative_count() {
    let ctx = ctx();
    let args = altcanton_model::fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => -1i64};
    assert!(matches!(precond(&ctx, &pkg(&ctx), &CodeRef::new("counter", "Counter"), &args).await, Err(altcanton_execution::interp::ExErr::Reject(_))));
}
