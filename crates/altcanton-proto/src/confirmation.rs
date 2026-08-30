//! Model <-> proto conversion for the confirmation protocol (§7.2).
//!
//! Kept out of `codec.rs`, which owns the `Transaction` wire. The two share
//! `CodecError` and the scalar helpers and nothing else.
//!
//! Encoding is infallible: every model value has a wire shape. Decoding takes
//! bytes off the sequencer stream, so every message here is untrusted. proto3
//! makes each `oneof` and each message field optional and cannot constrain the
//! length of `bytes`, so decoding reports a `CodecError` rather than trusting
//! the sender.

use crate::codec::{args_to_proto, proto_to_args, ps, sp, sp_required, CodecError};
use crate::confirmation_proto as conf;
use crate::transaction as tx;
use altcanton_model::transaction::{Create, Fetch};
use altcanton_model::{CodeRef, ContractId, PartyId, Seed};
use altcanton_validation::hash::{FieldHashes, Hash};
use altcanton_validation::{
    Anchor, AncestorStep, CoreAction, CoreExercise, CoreKind, Informee, InputContract, Role,
    Subview, TopView, View, ViewEnvelope,
};

fn h(x: Hash) -> Vec<u8> { x.0.to_vec() }

fn hash_of(b: &[u8]) -> Result<Hash, CodecError> {
    let a: [u8; 32] = b.try_into().map_err(|_| CodecError::BadHashLength(b.len()))?;
    Ok(Hash(a))
}

fn seed_of(b: &[u8]) -> Result<Seed, CodecError> {
    let a: [u8; 32] = b.try_into().map_err(|_| CodecError::BadSeedLength(b.len()))?;
    Ok(Seed(a))
}

fn code_ref(c: &CodeRef) -> tx::CodeRef {
    tx::CodeRef { module: c.module.clone(), name: c.name.clone() }
}

fn code_ref_of(c: &Option<tx::CodeRef>, path: &'static str) -> Result<CodeRef, CodecError> {
    let cr = c.as_ref().ok_or(CodecError::MissingField(path))?;
    Ok(CodeRef::new(cr.module.clone(), cr.name.clone()))
}

fn informee(i: &Informee) -> conf::Informee {
    conf::Informee { party: i.party.0.clone(), confirming: matches!(i.role, Role::Confirming) }
}

fn informee_of(p: &conf::Informee) -> Informee {
    Informee {
        party: PartyId(p.party.clone()),
        role: if p.confirming { Role::Confirming } else { Role::Plain },
    }
}

fn input_contract(c: &InputContract) -> conf::InputContract {
    conf::InputContract {
        contract_id: c.contract_id.0.clone(),
        code_ref: Some(code_ref(&c.code_ref)),
        signatories: ps(&c.signatories),
        observers: ps(&c.observers),
        arguments: args_to_proto(&c.arguments),
    }
}

fn input_contract_of(p: &conf::InputContract) -> Result<InputContract, CodecError> {
    Ok(InputContract {
        contract_id: ContractId(p.contract_id.clone()),
        code_ref: code_ref_of(&p.code_ref, "InputContract.code_ref")?,
        signatories: sp(&p.signatories),
        observers: sp(&p.observers),
        arguments: proto_to_args(&p.arguments)?,
    })
}

fn core_exercise(e: &CoreExercise) -> conf::CoreExercise {
    conf::CoreExercise {
        target: e.target.0.clone(),
        choice: e.choice.clone(),
        actors: ps(&e.actors),
        choice_observers: ps(&e.choice_observers),
        argument: args_to_proto(&e.argument),
        consuming: e.consuming,
    }
}

fn core_exercise_of(p: &conf::CoreExercise) -> Result<CoreExercise, CodecError> {
    Ok(CoreExercise {
        target: ContractId(p.target.clone()),
        choice: p.choice.clone(),
        actors: sp_required(&p.actors, "CoreExercise.actors")?,
        choice_observers: sp(&p.choice_observers),
        argument: proto_to_args(&p.argument)?,
        consuming: p.consuming,
    })
}

// `create` and `fetch` reuse `transaction.Create`/`transaction.Fetch` on the
// wire (§7.2), the same messages `codec.rs` builds for a root `Action`. Its
// builders are private to that module, so the conversion is repeated here for
// the core's own `Create`/`Fetch`.
fn core_create(c: &Create) -> tx::Create {
    tx::Create {
        contract_id: c.contract_id.0.clone(),
        code_ref: Some(code_ref(&c.code_ref)),
        signatories: ps(&c.signatories),
        observers: ps(&c.observers),
        arguments: args_to_proto(&c.arguments),
    }
}

fn core_create_of(p: &tx::Create) -> Result<Create, CodecError> {
    Ok(Create {
        contract_id: ContractId(p.contract_id.clone()),
        code_ref: code_ref_of(&p.code_ref, "Create.code_ref")?,
        signatories: sp_required(&p.signatories, "Create.signatories")?,
        observers: sp(&p.observers),
        arguments: proto_to_args(&p.arguments)?,
    })
}

fn core_fetch(f: &Fetch) -> tx::Fetch {
    tx::Fetch { target: f.target.0.clone(), actors: ps(&f.actors) }
}

fn core_fetch_of(p: &tx::Fetch) -> Result<Fetch, CodecError> {
    Ok(Fetch {
        target: ContractId(p.target.clone()),
        actors: sp_required(&p.actors, "Fetch.actors")?,
    })
}

fn core_action(a: &CoreAction) -> conf::CoreAction {
    let (has_parent, parent_index, parent_position) = match a.parent {
        None => (false, 0, 0),
        Some(anchor) => (true, anchor.core_index as u32, anchor.position),
    };
    let kind = match &a.kind {
        CoreKind::Create(c) => conf::core_action::Kind::Create(core_create(c)),
        CoreKind::Exercise(e) => conf::core_action::Kind::Exercise(core_exercise(e)),
        CoreKind::Fetch(f) => conf::core_action::Kind::Fetch(core_fetch(f)),
    };
    conf::CoreAction {
        node_seed: a.node_seed.0.to_vec(),
        has_parent,
        parent_index,
        parent_position,
        kind: Some(kind),
    }
}

fn core_action_of(p: &conf::CoreAction) -> Result<CoreAction, CodecError> {
    // `has_parent == false` wins whatever the two index fields hold: proto3
    // cannot make them absent, so the flag is the only signal.
    let parent = p.has_parent.then_some(Anchor {
        core_index: p.parent_index as usize,
        position: p.parent_position,
    });
    let kind = match p.kind.as_ref().ok_or(CodecError::MissingField("CoreAction.kind"))? {
        conf::core_action::Kind::Create(c) => CoreKind::Create(core_create_of(c)?),
        conf::core_action::Kind::Exercise(e) => CoreKind::Exercise(core_exercise_of(e)?),
        conf::core_action::Kind::Fetch(f) => CoreKind::Fetch(core_fetch_of(f)?),
    };
    Ok(CoreAction { node_seed: seed_of(&p.node_seed)?, parent, kind })
}

fn subview(s: &Subview) -> conf::Subview {
    conf::Subview {
        anchor_core_index: s.anchor.core_index as u32,
        anchor_position: s.anchor.position,
        view: Some(full_view(&s.view)),
    }
}

fn subview_of(p: &conf::Subview) -> Result<Subview, CodecError> {
    let view = p.view.as_ref().ok_or(CodecError::MissingField("Subview.view"))?;
    Ok(Subview {
        anchor: Anchor { core_index: p.anchor_core_index as usize, position: p.anchor_position },
        view: full_view_of(view)?,
    })
}

// Five fields each way and no hash: a `View` carries no `view_hash` field
// (§19.1 decision 6), so neither direction has one to carry.
fn full_view(v: &View) -> conf::FullView {
    conf::FullView {
        core: v.core.iter().map(core_action).collect(),
        inputs: v.inputs.iter().map(input_contract).collect(),
        informees: v.informees.iter().map(informee).collect(),
        threshold: v.threshold as u32,
        subviews: v.subviews.iter().map(subview).collect(),
    }
}

fn full_view_of(p: &conf::FullView) -> Result<View, CodecError> {
    Ok(View {
        core: p.core.iter().map(core_action_of).collect::<Result<_, _>>()?,
        inputs: p.inputs.iter().map(input_contract_of).collect::<Result<_, _>>()?,
        informees: p.informees.iter().map(informee_of).collect(),
        threshold: p.threshold as usize,
        subviews: p.subviews.iter().map(subview_of).collect::<Result<_, _>>()?,
    })
}

fn ancestor_step(s: &AncestorStep) -> conf::AncestorStep {
    conf::AncestorStep {
        core_hash: h(s.fields.core),
        inputs_hash: h(s.fields.inputs),
        informee_hash: h(s.fields.informees),
        anchors_hash: h(s.fields.anchors),
        subview_hashes: s.subview_hashes.iter().map(|x| h(*x)).collect(),
    }
}

fn ancestor_step_of(p: &conf::AncestorStep) -> Result<AncestorStep, CodecError> {
    Ok(AncestorStep {
        fields: FieldHashes {
            core: hash_of(&p.core_hash)?,
            inputs: hash_of(&p.inputs_hash)?,
            informees: hash_of(&p.informee_hash)?,
            anchors: hash_of(&p.anchors_hash)?,
        },
        subview_hashes: p.subview_hashes.iter().map(|b| hash_of(b)).collect::<Result<_, _>>()?,
    })
}

fn top_view(t: &TopView) -> conf::TopView {
    conf::TopView {
        spine: t.spine.iter().map(ancestor_step).collect(),
        view: Some(full_view(&t.view)),
    }
}

fn top_view_of(p: &conf::TopView) -> Result<TopView, CodecError> {
    let view = p.view.as_ref().ok_or(CodecError::MissingField("TopView.view"))?;
    Ok(TopView {
        spine: p.spine.iter().map(ancestor_step_of).collect::<Result<_, _>>()?,
        view: full_view_of(view)?,
    })
}

pub fn encode_view_envelope(e: &ViewEnvelope) -> conf::ViewEnvelope {
    conf::ViewEnvelope {
        root_hash: h(e.root_hash),
        submitters: ps(&e.submitters),
        root_view_hashes: e.root_view_hashes.iter().map(|x| h(*x)).collect(),
        tops: e.tops.iter().map(top_view).collect(),
    }
}

pub fn decode_view_envelope(p: &conf::ViewEnvelope) -> Result<ViewEnvelope, CodecError> {
    Ok(ViewEnvelope {
        root_hash: hash_of(&p.root_hash)?,
        submitters: sp(&p.submitters),
        root_view_hashes: p.root_view_hashes.iter().map(|b| hash_of(b)).collect::<Result<_, _>>()?,
        tops: p.tops.iter().map(top_view_of).collect::<Result<_, _>>()?,
    })
}

pub fn encode_view_envelope_bytes(e: &ViewEnvelope) -> Vec<u8> {
    use prost::Message;
    encode_view_envelope(e).encode_to_vec()
}

pub fn decode_view_envelope_bytes(b: &[u8]) -> Result<ViewEnvelope, CodecError> {
    use prost::Message;
    decode_view_envelope(&conf::ViewEnvelope::decode(b)?)
}
