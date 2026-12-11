//! #260 (R11): a Rust client decodes what the read API returns into the contract's own
//! types, through the `FromValue` that `#[derive(Payload)]` writes, so a contract and its
//! client share one type definition. (`client` is the sequencer client; this one reads the
//! participant.)
//!
//! **Helpers match events by kind and template, never by position**: under `ACS_DELTA` a
//! non-consuming exercise leaves no event and a result never comes back, so what sits at
//! a position depends on the shape.

use altcanton_contract::{ContractId, FromValue, Interface, InterfaceChoice, Template};
use altcanton_proto::ledger::{self as pb, event::Event};

/// A proto value as the contract crate's, through the model's strict arena check.
pub fn guest_value(v: &altcanton_proto::transaction::Value) -> Result<altcanton_contract::Value, String> {
    altcanton_proto::codec::value_from_proto(v).map(|v| v.to_guest())
}

fn same_template<T: Template>(id: Option<&altcanton_proto::transaction::CodeRef>) -> bool {
    id.is_some_and(|c| c.module == T::MODULE && c.name == <T as Template>::NAME)
}

/// Every contract of template `T` the transaction creates, with its typed id and payload.
pub fn created<T: Template>(tx: &pb::Transaction) -> Result<Vec<(ContractId<T>, T)>, String> {
    let mut out = Vec::new();
    for e in &tx.events {
        let Some(Event::Created(c)) = &e.event else { continue };
        if !same_template::<T>(c.template_id.as_ref()) { continue; }
        out.push(created_event::<T>(c)?);
    }
    Ok(out)
}

/// One created event as `T`. Refuses an event of another template.
pub fn created_event<T: Template>(c: &pb::CreatedEvent) -> Result<(ContractId<T>, T), String> {
    if !same_template::<T>(c.template_id.as_ref()) {
        return Err(format!("contract {} is not a {}:{}", c.contract_id, T::MODULE, <T as Template>::NAME));
    }
    let args = c.create_arguments.as_ref().ok_or("create_arguments is not set")?;
    let payload = T::from_value(guest_value(args)?)?;
    Ok((ContractId::new(c.contract_id.clone()), payload))
}

/// The results of every exercise of `choice` the transaction holds, decoded as `R`, in node
/// order. Empty under `ACS_DELTA`, which carries no exercise.
pub fn exercise_results<R: FromValue>(tx: &pb::Transaction, choice: &str) -> Result<Vec<R>, String> {
    let mut out = Vec::new();
    for e in &tx.events {
        let Some(Event::Exercised(x)) = &e.event else { continue };
        if x.choice != choice { continue; }
        let v = x.exercise_result.as_ref()
            .ok_or_else(|| format!("the exercise of {choice} at node {} carries no result", x.node_id))?;
        out.push(R::from_value(guest_value(v)?)?);
    }
    Ok(out)
}

/// A `LEDGER_EFFECTS` format, wildcard, for `parties`: what a client asks for to get
/// exercise results back.
pub fn ledger_effects_for<'a>(parties: impl IntoIterator<Item = &'a str>) -> pb::TransactionFormat {
    pb::TransactionFormat { event_format: Some(wildcard_for(parties)),
        transaction_shape: pb::TransactionShape::LedgerEffects as i32 }
}

/// An `ACS_DELTA` format, wildcard, for `parties`.
pub fn acs_delta_for<'a>(parties: impl IntoIterator<Item = &'a str>) -> pb::TransactionFormat {
    pb::TransactionFormat { event_format: Some(wildcard_for(parties)),
        transaction_shape: pb::TransactionShape::AcsDelta as i32 }
}

/// Every party in `parties`, wildcard.
pub fn wildcard_for<'a>(parties: impl IntoIterator<Item = &'a str>) -> pb::EventFormat {
    pb::EventFormat {
        filters_by_party: parties.into_iter().map(|p| (p.to_string(), pb::Filters::default())).collect(),
        filters_for_any_party: None,
        verbose: false,
    }
}

/// `format` with every filter asking for `created_event_blob` (#316, D2). A party with no
/// filter at all, which is a wildcard, gets an explicit wildcard that asks for it.
pub fn with_blobs(mut format: pb::EventFormat) -> pb::EventFormat {
    use pb::cumulative_filter::IdentifierFilter as F;
    let ask = |f: &mut pb::Filters| {
        if f.cumulative.is_empty() {
            f.cumulative.push(pb::CumulativeFilter { identifier_filter: None });
        }
        for c in &mut f.cumulative {
            match &mut c.identifier_filter {
                Some(F::WildcardFilter(w)) => w.include_created_event_blob = true,
                Some(F::TemplateFilter(t)) => t.include_created_event_blob = true,
                Some(F::InterfaceFilter(i)) => i.include_created_event_blob = true,
                None => c.identifier_filter = Some(F::WildcardFilter(pb::WildcardFilter {
                    include_created_event_blob: true })),
            }
        }
    };
    format.filters_by_party.values_mut().for_each(ask);
    if let Some(f) = format.filters_for_any_party.as_mut() { ask(f) }
    format
}

/// The contract a created event's `created_event_blob` discloses (#316, D14's read half):
/// decoded strictly, and authenticated, so its id must recompute and must be the event's.
/// Fails on an event read without the blob, naming the contract. [`disclose`] wraps a blob for
/// a command with its domain and reassignment counter.
pub fn blob_contract(c: &pb::CreatedEvent) -> Result<altcanton_validation::InputContract, String> {
    if c.created_event_blob.is_empty() {
        return Err(format!("contract {} was read without its blob: ask with include_created_event_blob",
            c.contract_id));
    }
    let contract = altcanton_proto::confirmation::decode_contract_blob(&c.created_event_blob)
        .map_err(|e| format!("contract {}: {e}", c.contract_id))?;
    if contract.derived_id() != contract.contract_id {
        return Err(format!("contract {}: the blob's fields do not derive its id", c.contract_id));
    }
    if contract.contract_id.0 != c.contract_id {
        return Err(format!("contract {}: the blob is of contract {}", c.contract_id, contract.contract_id.0));
    }
    Ok(contract)
}

/// A disclosed contract for a command (#316, D14), from an active contract read with
/// `include_created_event_blob`: its blob, id and template, and the domain and reassignment
/// counter it sits at, which the submitter routes by and declares the nullifier with. Fails,
/// as [`blob_contract`] does, on an event read without the blob or a blob that is not the
/// event's.
pub fn disclose(c: &pb::ActiveContract) -> Result<altcanton_proto::participant::DisclosedContract, String> {
    let event = c.created_event.as_ref().ok_or("an active contract without its created event")?;
    let mut d = disclose_created(event, &c.domain)?;
    d.reassignment_counter = Some(c.reassignment_counter);
    Ok(d)
}

/// [`disclose`], from a created event read off the update stream at the contract's creation on
/// `domain`, the transaction's: its reassignment counter there is 0, which the field's default
/// says. A contract reassigned since needs its counter from the active contracts.
pub fn disclose_created(c: &pb::CreatedEvent, domain: &str)
    -> Result<altcanton_proto::participant::DisclosedContract, String>
{
    let contract = blob_contract(c)?;
    Ok(altcanton_proto::participant::DisclosedContract {
        created_event_blob: c.created_event_blob.clone(),
        contract_id: contract.contract_id.0,
        template_id: Some(altcanton_proto::transaction::CodeRef { module: contract.code_ref.module.clone(),
            name: contract.code_ref.name.clone() }),
        domain: (!domain.is_empty()).then(|| domain.to_string()),
        reassignment_counter: None,
    })
}

/// `parties`, each filtered to template `T`.
pub fn template_for<'a, T: Template>(parties: impl IntoIterator<Item = &'a str>) -> pb::EventFormat {
    let filter = pb::Filters { cumulative: vec![pb::CumulativeFilter { identifier_filter: Some(
        pb::cumulative_filter::IdentifierFilter::TemplateFilter(pb::TemplateFilter {
            template_id: Some(altcanton_proto::transaction::CodeRef {
                module: T::MODULE.to_string(), name: <T as Template>::NAME.to_string() }),
            include_created_event_blob: false })) }] };
    pb::EventFormat {
        filters_by_party: parties.into_iter().map(|p| (p.to_string(), filter.clone())).collect(),
        filters_for_any_party: None,
        verbose: false,
    }
}

/// A create command for `tpl`, its code ref and arguments taken from the one value, so a
/// client cannot pair one template's ref with another's fields.
pub fn create_command<T: Template>(tpl: &T) -> altcanton_proto::participant::Command {
    use altcanton_proto::participant::{command::Kind, Arguments, Command, CreateCommand};
    altcanton_contract::create_args(tpl, |module, name, fields| Command { kind: Some(Kind::Create(CreateCommand {
        code_ref: Some(altcanton_proto::transaction::CodeRef { module: module.into(), name: name.into() }),
        arguments: Some(Arguments { fields: fields_to_proto(fields) }),
    })) })
}

/// An exercise command of `arg` on `target`. It names the choice's template beside the
/// choice, so the host refuses a command aimed at another package's contract.
pub fn exercise_command<C: altcanton_contract::Choice>(target: &ContractId<C::Tpl>, arg: &C)
    -> altcanton_proto::participant::Command
{
    use altcanton_proto::participant::{command::Kind, Arguments, Command, ExerciseCommand};
    altcanton_contract::exercise_args(arg, |module, name, choice, fields| Command { kind: Some(Kind::Exercise(ExerciseCommand {
        target: target.as_str().to_string(),
        choice: choice.into(),
        argument: Some(Arguments { fields: fields_to_proto(fields) }),
        code_ref: Some(altcanton_proto::transaction::CodeRef { module: module.into(), name: name.into() }),
        interface: None,
    })) })
}

/// An exercise command of interface choice `arg` on `target` (#264, I11). It names the
/// interface, never the template, so it serves a contract of any template that implements it.
pub fn interface_exercise_command<C: InterfaceChoice>(target: &ContractId<C::Iface>, arg: &C)
    -> altcanton_proto::participant::Command
{
    use altcanton_proto::participant::{command::Kind, Arguments, Command, ExerciseCommand};
    altcanton_contract::interface_exercise_args(arg, |module, name, choice, fields| Command {
        kind: Some(Kind::Exercise(ExerciseCommand {
            target: target.as_str().to_string(),
            choice: choice.into(),
            argument: Some(Arguments { fields: fields_to_proto(fields) }),
            code_ref: None,
            interface: Some(altcanton_proto::transaction::CodeRef { module: module.into(), name: name.into() }),
        })) })
}

/// A fetch of `target` through interface `I` (#264, I11).
pub fn interface_fetch_command<I: Interface + ?Sized>(target: &ContractId<I>) -> altcanton_proto::participant::Command {
    use altcanton_proto::participant::{command::Kind, Command, FetchCommand};
    Command { kind: Some(Kind::Fetch(FetchCommand { target: target.as_str().to_string(),
        interface: Some(interface_ref::<I>()) })) }
}

fn interface_ref<I: Interface + ?Sized>() -> altcanton_proto::transaction::CodeRef {
    altcanton_proto::transaction::CodeRef { module: I::MODULE.to_string(), name: I::NAME.to_string() }
}

/// `parties`, each filtered to the contracts that implement interface `I`, asking for each
/// one's view (#264, I11).
pub fn interface_for<'a, I: Interface + ?Sized>(parties: impl IntoIterator<Item = &'a str>) -> pb::EventFormat {
    let f = pb::Filters { cumulative: vec![pb::CumulativeFilter { identifier_filter: Some(
        pb::cumulative_filter::IdentifierFilter::InterfaceFilter(pb::InterfaceFilter {
            interface_id: Some(interface_ref::<I>()), include_interface_view: true,
            include_created_event_blob: false })) }] };
    pb::EventFormat { filters_by_party: parties.into_iter().map(|p| (p.to_string(), f.clone())).collect(),
        filters_for_any_party: None, verbose: false }
}

/// `c`'s view as interface `I`, decoded: its id, typed as an `I`, and the view. Refuses an event
/// that carries no successful view of `I`, naming the view's status when it failed.
pub fn interface_view<I: Interface + ?Sized>(c: &pb::CreatedEvent) -> Result<(ContractId<I>, I::View), String> {
    let want = interface_ref::<I>();
    let v = c.interface_views.iter().find(|v| v.interface_id.as_ref() == Some(&want))
        .ok_or_else(|| format!("contract {} carries no view of {}:{}", c.contract_id, I::MODULE, I::NAME))?;
    let status = v.view_status.as_ref().ok_or("view_status is not set")?;
    if status.code != 0 {
        return Err(format!("the view of {} as {}:{} failed ({}): {}", c.contract_id, I::MODULE, I::NAME,
            status.code, status.message));
    }
    let value = v.view_value.as_ref().ok_or("view_value is not set")?;
    Ok((ContractId::new(c.contract_id.clone()), I::View::from_value(guest_value(value)?)?))
}

fn fields_to_proto(fields: std::collections::BTreeMap<String, altcanton_contract::Value>)
    -> Vec<altcanton_proto::transaction::FieldEntry>
{
    altcanton_proto::codec::args_to_proto(&altcanton_model::FieldMap::from_guest(fields)
        .expect("a guest type writes valid values"))
}
