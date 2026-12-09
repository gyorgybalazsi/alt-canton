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

use crate::crypto::{decode_present_signature, decode_signature, encode_signature};
use altcanton_model::Signature;
use crate::codec::{args_from_bytes, args_to_bytes, ps, sp, sp_required, CodecError};
use crate::confirmation_proto as conf;
// The participant service's generated code names these two as
// `super::confirmation::*`, which is this module, not the wire types'. They are
// re-exported for it alone; this file still reaches them through `conf::`.
#[doc(hidden)]
pub use crate::confirmation_proto::{FullView, PartySignature};
use crate::transaction as tx;
use altcanton_model::transaction::{Create, Fetch};
use altcanton_model::{CodeRef, ContractId, PartyId, Seed};
use altcanton_validation::hash::{FieldHashes, Hash};
use altcanton_validation::reason::ReasonCode;
use altcanton_validation::{
    Anchor, AncestorStep, ConfirmationResponse, CoreAction, CoreExercise, CoreKind,
    CountedResponse, Informee, InformeeTree, InformeeView, InputContract, Role, SettlementNotice,
    Subview, TopView, Verdict, View, ViewEnvelope, ViewRejection, ViewResponse,
};

fn h(x: Hash) -> Vec<u8> { x.0.to_vec() }

fn hash_of(b: &[u8]) -> Result<Hash, CodecError> {
    let a: [u8; 32] = b.try_into().map_err(|_| CodecError::BadHashLength(b.len()))?;
    Ok(Hash(a))
}

/// Piece 5-2: every singular signature is required, of a known scheme and that
/// scheme's exact length (#285 A1), so a dropped one fails to decode, as a
/// dropped hash does.
fn sig_of(s: &Option<crate::crypto_proto::Signature>, field: &'static str) -> Result<Signature, CodecError> {
    decode_signature(s.as_ref(), field)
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
        package: c.package.0.to_vec(),
        arguments: args_to_bytes(&c.arguments),
        salt: c.salt.0.to_vec(),
        created_at: c.created_at,
    }
}

fn input_contract_of(p: &conf::InputContract) -> Result<InputContract, CodecError> {
    Ok(InputContract { package: crate::codec::package_of(&p.package, "InputContract.package")?,
        contract_id: ContractId(p.contract_id.clone()),
        salt: crate::codec::salt_of(&p.salt, "InputContract.salt")?,
        created_at: crate::codec::created_at_of(p.created_at, "InputContract.created_at")?,
        code_ref: code_ref_of(&p.code_ref, "InputContract.code_ref")?,
        signatories: sp(&p.signatories),
        observers: sp(&p.observers),
        arguments: args_from_bytes(&p.arguments, "InputContract.arguments")?,
    })
}

fn core_exercise(e: &CoreExercise) -> conf::CoreExercise {
    conf::CoreExercise {
        target: e.target.0.clone(),
        choice: e.choice.clone(),
        actors: ps(&e.actors),
        choice_observers: ps(&e.choice_observers),
        argument: args_to_bytes(&e.argument),
        consuming: e.consuming,
        interface: crate::codec::interface_to_proto(&e.interface),
    }
}

fn core_exercise_of(p: &conf::CoreExercise) -> Result<CoreExercise, CodecError> {
    Ok(CoreExercise {
        target: ContractId(p.target.clone()),
        choice: p.choice.clone(),
        actors: sp_required(&p.actors, "CoreExercise.actors")?,
        choice_observers: sp(&p.choice_observers),
        argument: args_from_bytes(&p.argument, "CoreExercise.argument")?,
        consuming: p.consuming,
        interface: crate::codec::interface_of(&p.interface, "CoreExercise.interface.code_ref",
            "CoreExercise.interface.package")?,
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
        package: c.package.0.to_vec(),
        arguments: args_to_bytes(&c.arguments),
        salt: c.salt.0.to_vec(),
        created_at: c.created_at,
    }
}

fn core_create_of(p: &tx::Create) -> Result<Create, CodecError> {
    Ok(Create { package: crate::codec::package_of(&p.package, "Create.package")?,
        contract_id: ContractId(p.contract_id.clone()),
        salt: crate::codec::salt_of(&p.salt, "Create.salt")?,
        created_at: crate::codec::created_at_of(p.created_at, "Create.created_at")?,
        code_ref: code_ref_of(&p.code_ref, "Create.code_ref")?,
        signatories: sp_required(&p.signatories, "Create.signatories")?,
        observers: sp(&p.observers),
        arguments: args_from_bytes(&p.arguments, "Create.arguments")?,
    })
}

fn core_fetch(f: &Fetch) -> tx::Fetch {
    tx::Fetch { target: f.target.0.clone(), actors: ps(&f.actors),
        interface: crate::codec::interface_to_proto(&f.interface) }
}

fn core_fetch_of(p: &tx::Fetch) -> Result<Fetch, CodecError> {
    Ok(Fetch {
        target: ContractId(p.target.clone()),
        actors: sp_required(&p.actors, "Fetch.actors")?,
        interface: crate::codec::interface_of(&p.interface, "Fetch.interface.code_ref",
            "Fetch.interface.package")?,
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
/// A view on the wire, as `Prepare` returns it for a wallet (piece 5-3, K5).
pub fn encode_full_view(v: &View) -> conf::FullView { full_view(v) }

/// The inverse of [`encode_full_view`]: the untrusted path, as every decode is.
pub fn decode_full_view(p: &conf::FullView) -> Result<View, CodecError> { full_view_of(p) }

/// The one `ContractBlob` version this build writes and reads (#316, D1).
pub const CONTRACT_BLOB_VERSION: u32 = 1;

/// A contract's disclosable form, `CreatedEvent.created_event_blob` (#316, D1): a
/// `ContractBlob` of version 1 around the contract's `InputContract`, encoded.
pub fn encode_contract_blob(c: &InputContract) -> Vec<u8> {
    use prost::Message;
    crate::ledger::ContractBlob { version: CONTRACT_BLOB_VERSION, contract: Some(input_contract(c)) }
        .encode_to_vec()
}

/// The inverse of [`encode_contract_blob`], on the untrusted path: a client hands the bytes
/// in. It refuses any version but 1, decodes the contract with the strict rules a view's
/// input copy meets, and refuses bytes that are not exactly what [`encode_contract_blob`]
/// writes for the result (an unknown field, a repeated or reordered one), so one contract
/// has one blob and two blobs compare by their bytes. It does **not** authenticate the
/// copy: a caller recomputes the id (`InputContract::derived_id`) where it uses one, as
/// Canton authenticates on use.
pub fn decode_contract_blob(b: &[u8]) -> Result<InputContract, CodecError> {
    use prost::Message;
    let blob = crate::ledger::ContractBlob::decode(b)?;
    if blob.version != CONTRACT_BLOB_VERSION {
        return Err(CodecError::UnknownBlobVersion(blob.version));
    }
    let c = input_contract_of(blob.contract.as_ref().ok_or(CodecError::MissingField("ContractBlob.contract"))?)?;
    if encode_contract_blob(&c) != b { return Err(CodecError::NonCanonicalBlob); }
    Ok(c)
}

/// One external submitter's signature on the wire.
pub fn encode_party_signature(party: &PartyId, signature: &Signature) -> conf::PartySignature {
    conf::PartySignature { party: party.0.clone(), signature: Some(encode_signature(signature)) }
}

pub fn decode_party_signature(p: &conf::PartySignature) -> Result<(PartyId, Signature), CodecError> {
    Ok((PartyId(p.party.clone()), sig_of(&p.signature, "PartySignature.signature")?))
}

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
        ledger_time: Some(e.ledger_time),
        request_signature: Some(encode_signature(&e.request_signature)),
        party_signatures: e.party_signatures.iter().map(|(p, s)| encode_party_signature(p, s)).collect(),
    }
}

pub fn decode_view_envelope(p: &conf::ViewEnvelope) -> Result<ViewEnvelope, CodecError> {
    Ok(ViewEnvelope {
        root_hash: hash_of(&p.root_hash)?,
        submitters: sp(&p.submitters),
        root_view_hashes: p.root_view_hashes.iter().map(|b| hash_of(b)).collect::<Result<_, _>>()?,
        ledger_time: ledger_time_of(p.ledger_time.ok_or(CodecError::MissingField("ViewEnvelope.ledger_time"))?,
            "ViewEnvelope.ledger_time")?,
        tops: p.tops.iter().map(top_view_of).collect::<Result<_, _>>()?,
        request_signature: sig_of(&p.request_signature, "ViewEnvelope.request_signature")?,
        party_signatures: p.party_signatures.iter().map(decode_party_signature).collect::<Result<_, _>>()?,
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

fn informee_view(v: &InformeeView) -> conf::InformeeView {
    conf::InformeeView {
        view_hash: h(v.view_hash),
        core_hash: h(v.core_hash),
        inputs_hash: h(v.inputs_hash),
        anchors_hash: h(v.anchors_hash),
        informees: v.informees.iter().map(informee).collect(),
        threshold: v.threshold as u32,
        subview_hashes: v.subview_hashes.iter().map(|x| h(*x)).collect(),
    }
}

fn informee_view_of(p: &conf::InformeeView) -> Result<InformeeView, CodecError> {
    Ok(InformeeView {
        view_hash: hash_of(&p.view_hash)?,
        core_hash: hash_of(&p.core_hash)?,
        inputs_hash: hash_of(&p.inputs_hash)?,
        anchors_hash: hash_of(&p.anchors_hash)?,
        informees: p.informees.iter().map(informee_of).collect(),
        threshold: p.threshold as usize,
        subview_hashes: p.subview_hashes.iter().map(|b| hash_of(b)).collect::<Result<_, _>>()?,
    })
}

/// A ledger time a store can record, or the codec's refusal (the ledger time
/// design, L2). The same range bounds a payload's `Timestamp`.
fn ledger_time_of(micros: i64, field: &'static str) -> Result<i64, CodecError> {
    if altcanton_model::value::timestamp_is_storable(micros) { Ok(micros) }
    else { Err(CodecError::UnstorableLedgerTime { field, micros }) }
}

pub fn encode_informee_tree(t: &InformeeTree) -> conf::InformeeTree {
    conf::InformeeTree {
        root_hash: h(t.root_hash),
        submitters_hash: h(t.submitters_hash),
        root_view_hashes: t.root_view_hashes.iter().map(|x| h(*x)).collect(),
        ledger_time: t.ledger_time,
        views: t.views.iter().map(informee_view).collect(),
        request_signature: Some(encode_signature(&t.request_signature)),
    }
}

pub fn decode_informee_tree(p: &conf::InformeeTree) -> Result<InformeeTree, CodecError> {
    Ok(InformeeTree {
        root_hash: hash_of(&p.root_hash)?,
        submitters_hash: hash_of(&p.submitters_hash)?,
        root_view_hashes: p.root_view_hashes.iter().map(|b| hash_of(b)).collect::<Result<_, _>>()?,
        ledger_time: p.ledger_time.map(|t| ledger_time_of(t, "InformeeTree.ledger_time")).transpose()?,
        views: p.views.iter().map(informee_view_of).collect::<Result<_, _>>()?,
        request_signature: sig_of(&p.request_signature, "InformeeTree.request_signature")?,
    })
}

pub fn encode_informee_tree_bytes(t: &InformeeTree) -> Vec<u8> {
    use prost::Message;
    encode_informee_tree(t).encode_to_vec()
}

pub fn decode_informee_tree_bytes(b: &[u8]) -> Result<InformeeTree, CodecError> {
    use prost::Message;
    decode_informee_tree(&conf::InformeeTree::decode(b)?)
}

// §7.2's code is the closed set `ReasonCode` enumerates. An unrecognised
// string has nothing for the mediator's aggregation or §11's warnings to key
// on, so it is `UnknownReasonCode` rather than a fallback code.
fn reject_reason(r: &ViewRejection) -> conf::RejectReason {
    conf::RejectReason { code: r.code.as_str().into(), detail: r.detail.clone() }
}

fn reject_reason_of(p: &conf::RejectReason) -> Result<ViewRejection, CodecError> {
    let code =
        ReasonCode::from_wire(&p.code).ok_or_else(|| CodecError::UnknownReasonCode(p.code.clone()))?;
    Ok(ViewRejection { code, detail: p.detail.clone() })
}

fn view_response(r: &ViewResponse) -> conf::ViewResponse {
    conf::ViewResponse {
        view_hash: h(r.view_hash),
        parties: ps(&r.parties),
        approve: r.approve,
        reason: r.reason.as_ref().map(reject_reason),
    }
}

fn view_response_of(p: &conf::ViewResponse) -> Result<ViewResponse, CodecError> {
    Ok(ViewResponse {
        view_hash: hash_of(&p.view_hash)?,
        parties: sp(&p.parties),
        approve: p.approve,
        reason: p.reason.as_ref().map(reject_reason_of).transpose()?,
    })
}

pub fn encode_confirmation_response(r: &ConfirmationResponse) -> conf::ConfirmationResponse {
    conf::ConfirmationResponse {
        root_hash: h(r.root_hash),
        views: r.views.iter().map(view_response).collect(),
        signature: Some(encode_signature(&r.signature)),
    }
}

// §7.2's message carries no sender field: `SequencedMessage.sender` is the
// one source of truth, and a second copy in the body could disagree with it.
pub fn decode_confirmation_response(
    p: &conf::ConfirmationResponse,
    sender: &str,
) -> Result<ConfirmationResponse, CodecError> {
    Ok(ConfirmationResponse {
        sender: sender.to_string(),
        root_hash: hash_of(&p.root_hash)?,
        views: p.views.iter().map(view_response_of).collect::<Result<_, _>>()?,
        signature: sig_of(&p.signature, "ConfirmationResponse.signature")?,
    })
}

pub fn encode_confirmation_response_bytes(r: &ConfirmationResponse) -> Vec<u8> {
    use prost::Message;
    encode_confirmation_response(r).encode_to_vec()
}

pub fn decode_confirmation_response_bytes(
    b: &[u8],
    sender: &str,
) -> Result<ConfirmationResponse, CodecError> {
    use prost::Message;
    decode_confirmation_response(&conf::ConfirmationResponse::decode(b)?, sender)
}

fn counted_response(c: &CountedResponse) -> conf::CountedResponse {
    conf::CountedResponse { view_hash: h(c.view_hash), party: c.party.0.clone(), approve: c.approve,
        participant: c.participant.clone() }
}

fn counted_response_of(p: &conf::CountedResponse) -> Result<CountedResponse, CodecError> {
    Ok(CountedResponse {
        view_hash: hash_of(&p.view_hash)?,
        party: PartyId(p.party.clone()),
        participant: if p.participant.is_empty() {
            return Err(CodecError::MissingField("CountedResponse.participant"));
        } else { p.participant.clone() },
        approve: p.approve,
    })
}

pub fn encode_verdict(v: &Verdict) -> conf::Verdict {
    conf::Verdict {
        root_hash: h(v.root_hash),
        approve: v.approve,
        reason: v.reason.as_ref().map(reject_reason),
        counted: v.counted.iter().map(counted_response).collect(),
        reject_view_hash: v.reject_view_hash.map(h),
        signature: Some(encode_signature(&v.signature)),
    }
}

pub fn decode_verdict(p: &conf::Verdict) -> Result<Verdict, CodecError> {
    Ok(Verdict {
        root_hash: hash_of(&p.root_hash)?,
        approve: p.approve,
        reason: p.reason.as_ref().map(reject_reason_of).transpose()?,
        counted: p.counted.iter().map(counted_response_of).collect::<Result<_, _>>()?,
        reject_view_hash: p.reject_view_hash.as_ref().map(|b| hash_of(b)).transpose()?,
        signature: sig_of(&p.signature, "Verdict.signature")?,
    })
}

/// The tag every notice carries. It is what stops these bytes decoding as a
/// `Verdict`, whose field 1 is a 32-byte hash.
pub const SETTLEMENT_NOTICE_KIND: &str = "settled";

/// §7.1's settlement notice. **The code travels and the detail never does:**
/// §7.2's set is closed and names no party, which is the same split `narrow`
/// makes for an addressed recipient.
pub fn encode_settlement_notice_bytes(n: &SettlementNotice) -> Vec<u8> {
    use prost::Message;
    conf::SettlementNotice {
        kind: SETTLEMENT_NOTICE_KIND.to_string(),
        root_hash: h(n.root_hash),
        approve: n.rejected.is_none(),
        reason_code: n.rejected.map(|c| c.as_str().to_string()).unwrap_or_default(),
        signature: Some(encode_signature(&n.signature)),
    }.encode_to_vec()
}

/// **A wrong `kind` is a decode failure, not a notice.** The field is the whole
/// discriminator, so accepting any string would let a `Verdict`'s root hash
/// arrive here as a 32-byte `kind` and be read as a settlement.
///
/// **A rejection must name a code in the closed set.** An approve carries none,
/// and a code outside §7.2's set is a malformed message rather than one to pass
/// along — the rule `decode_verdict` already follows.
pub fn decode_settlement_notice_bytes(b: &[u8]) -> Result<SettlementNotice, CodecError> {
    use prost::Message;
    let n = conf::SettlementNotice::decode(b)?;
    if n.kind != SETTLEMENT_NOTICE_KIND {
        return Err(CodecError::MissingField("SettlementNotice.kind"));
    }
    let rejected = if n.approve {
        None
    } else {
        Some(ReasonCode::from_wire(&n.reason_code)
            .ok_or_else(|| CodecError::UnknownReasonCode(n.reason_code.clone()))?)
    };
    Ok(SettlementNotice { root_hash: hash_of(&n.root_hash)?, rejected,
        signature: sig_of(&n.signature, "SettlementNotice.signature")? })
}

pub fn encode_verdict_bytes(v: &Verdict) -> Vec<u8> {
    use prost::Message;
    encode_verdict(v).encode_to_vec()
}

pub fn decode_verdict_bytes(b: &[u8]) -> Result<Verdict, CodecError> {
    use prost::Message;
    decode_verdict(&conf::Verdict::decode(b)?)
}

// ---- Piece 2c: reassignment ----

use altcanton_model::DomainId;
use altcanton_validation::reassignment::{ReassignmentEnvelope, ReassignmentKind, ReassignmentView};

/// The discriminator `ReassignmentEnvelope.kind` must carry. A string rather
/// than a bytes field, for the reason `SETTLEMENT_NOTICE_KIND` gives: a
/// `ViewEnvelope`'s field 1 is a 32-byte hash.
pub const REASSIGNMENT_KIND: &str = "reassignment";

fn domain_of(s: &str) -> Result<DomainId, CodecError> {
    DomainId::new(s).map_err(|_| CodecError::BadDomain(s.to_string()))
}

pub fn encode_reassignment_envelope_bytes(e: &ReassignmentEnvelope) -> Vec<u8> {
    use prost::Message;
    encode_reassignment_envelope(e).encode_to_vec()
}

/// The wire message itself, which `PrepareReassign` carries (piece 5-3, K13).
pub fn encode_reassignment_envelope(e: &ReassignmentEnvelope) -> conf::ReassignmentEnvelope {
    let v = &e.view;
    let kind = match &v.kind {
        ReassignmentKind::Unassign { target_topology_seq } =>
            conf::reassignment_view::Kind::Unassign(conf::Unassign {
                target_topology_seq: *target_topology_seq }),
        ReassignmentKind::Assign { unassignment_seq, reassignment_id } =>
            conf::reassignment_view::Kind::Assign(conf::Assign {
                unassignment_seq: *unassignment_seq, reassignment_id: h(*reassignment_id) }),
    };
    conf::ReassignmentEnvelope {
        kind: REASSIGNMENT_KIND.to_string(),
        submitter: e.submitter.0.clone(),
        view: Some(conf::ReassignmentView {
            seed: v.seed.0.to_vec(),
            counter: v.counter,
            source: v.source.as_str().to_string(),
            target: v.target.as_str().to_string(),
            contract: Some(input_contract(&v.contract)),
            informees: v.informees.iter().map(informee).collect(),
            threshold: v.threshold as u32,
            kind: Some(kind),
        }),
        request_signature: Some(encode_signature(&e.request_signature)),
        party_signatures: e.party_signatures.iter().map(encode_signature).collect(),
    }
}

/// **A wrong `kind` is a decode failure**, so a `ViewEnvelope` never reads as
/// a reassignment, and the reverse fails on its 12-byte root hash.
pub fn decode_reassignment_envelope_bytes(b: &[u8]) -> Result<ReassignmentEnvelope, CodecError> {
    use prost::Message;
    decode_reassignment_envelope(&conf::ReassignmentEnvelope::decode(b)?)
}

/// The inverse of [`encode_reassignment_envelope`]: the untrusted path.
pub fn decode_reassignment_envelope(e: &conf::ReassignmentEnvelope)
    -> Result<ReassignmentEnvelope, CodecError>
{
    if e.kind != REASSIGNMENT_KIND {
        return Err(CodecError::MissingField("ReassignmentEnvelope.kind"));
    }
    let v = e.view.as_ref().ok_or(CodecError::MissingField("ReassignmentEnvelope.view"))?;
    let kind = match v.kind.as_ref().ok_or(CodecError::MissingField("ReassignmentView.kind"))? {
        conf::reassignment_view::Kind::Unassign(u) =>
            ReassignmentKind::Unassign { target_topology_seq: u.target_topology_seq },
        conf::reassignment_view::Kind::Assign(a) => ReassignmentKind::Assign {
            unassignment_seq: a.unassignment_seq,
            reassignment_id: hash_of(&a.reassignment_id)?,
        },
    };
    Ok(ReassignmentEnvelope {
        request_signature: sig_of(&e.request_signature, "ReassignmentEnvelope.request_signature")?,
        party_signatures: e.party_signatures.iter()
            .map(|s| decode_present_signature(s, "ReassignmentEnvelope.party_signatures")).collect::<Result<_, _>>()?,
        submitter: PartyId(e.submitter.clone()),
        view: ReassignmentView {
            seed: seed_of(&v.seed)?,
            kind,
            contract: input_contract_of(
                v.contract.as_ref().ok_or(CodecError::MissingField("ReassignmentView.contract"))?)?,
            counter: v.counter,
            source: domain_of(&v.source)?,
            target: domain_of(&v.target)?,
            informees: v.informees.iter().map(informee_of).collect(),
            threshold: v.threshold as usize,
        },
    })
}
