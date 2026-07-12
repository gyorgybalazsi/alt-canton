use crate::builder::PartialTx;
use crate::host::{fresh_store, ComponentRegistry, Contract, Mode};
use crate::reader::ContractReader;
use crate::wire::split_code_ref;
use altcanton_model::PartyId;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub const MAX_DEPTH: u32 = 100;

#[derive(Debug)]
pub enum ExErr { Reject(String), Trap(anyhow::Error) }

// wasmtime 45 made `wasmtime::Error` a distinct type from `anyhow::Error` (no longer a type
// alias), so bindgen-generated call results (`wasmtime::Result<T>`) need an explicit conversion
// before they fit into `ExErr::Trap(anyhow::Error)`. The "anyhow" feature (on by default) provides
// `From<wasmtime::Error> for anyhow::Error`.
fn trap(e: wasmtime::Error) -> ExErr { ExErr::Trap(e.into()) }

#[derive(Clone)]
pub struct InterpCtx {
    pub registry: Rc<ComponentRegistry>,
    pub reader: Rc<dyn ContractReader>,
    pub builder: Rc<RefCell<PartialTx>>,
    pub depth: Rc<Cell<u32>>,
}

#[derive(Clone, Copy)]
pub enum PartyExport { Signatories, Observers, Controllers, ChoiceObservers }

pub fn party_list_export(ctx: &InterpCtx, code_ref: &str, which: PartyExport,
    contract_arg: &[u8], choice: &str, choice_arg: &[u8]) -> Result<Vec<PartyId>, ExErr> {
    let (module, template) = split_code_ref(code_ref);
    let comp = ctx.registry.get(module).map_err(ExErr::Trap)?;
    let mut store = fresh_store(ctx, Mode::Pure, vec![]);
    let b = Contract::instantiate(&mut store, comp, ctx.registry.linker()).map_err(trap)?;
    let raw = match which {
        PartyExport::Signatories => b.call_signatories(&mut store, template, contract_arg),
        PartyExport::Observers => b.call_observers(&mut store, template, contract_arg),
        PartyExport::Controllers => b.call_controllers(&mut store, template, contract_arg, choice, choice_arg),
        PartyExport::ChoiceObservers => b.call_choice_observers(&mut store, template, contract_arg, choice, choice_arg),
    }.map_err(trap)?;
    Ok(raw.into_iter().map(PartyId).collect())
}

pub fn consuming_of(ctx: &InterpCtx, code_ref: &str, choice: &str) -> Result<bool, ExErr> {
    let (module, template) = split_code_ref(code_ref);
    let comp = ctx.registry.get(module).map_err(ExErr::Trap)?;
    let mut store = fresh_store(ctx, Mode::Pure, vec![]);
    let b = Contract::instantiate(&mut store, comp, ctx.registry.linker()).map_err(trap)?;
    b.call_consuming(&mut store, template, choice).map_err(trap)
}

pub fn precond(ctx: &InterpCtx, code_ref: &str, contract_arg: &[u8]) -> Result<(), ExErr> {
    let (module, template) = split_code_ref(code_ref);
    let comp = ctx.registry.get(module).map_err(ExErr::Trap)?;
    let mut store = fresh_store(ctx, Mode::Pure, vec![]);
    let b = Contract::instantiate(&mut store, comp, ctx.registry.linker()).map_err(trap)?;
    match b.call_precond(&mut store, template, contract_arg).map_err(trap)? {
        Ok(()) => Ok(()),
        Err(msg) => Err(ExErr::Reject(format!("precondition failed: {msg}"))),
    }
}
