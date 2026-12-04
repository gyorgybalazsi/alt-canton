//! Model <-> proto conversion for the wire `Transaction`. A contract argument travels as
//! its canonical bytes (`altcanton_model::value`), and decoding runs the strict decoder
//! over them, so a peer's payload is validated as it arrives and its bytes are already
//! the bytes the hashes need.
//!
//! Encoding a transaction is infallible. Decoding is not: it takes bytes off the
//! sequencer stream.
//!
//! Decoding takes bytes straight off the sequencer stream, so every message here
//! is untrusted. proto3 makes each `oneof` and each message field optional on the
//! wire, and it cannot constrain the length of `bytes`. Decoding therefore
//! reports a `CodecError` instead of trusting the sender.

use crate::transaction as tx;
use altcanton_model::fieldmap::{canonical_bytes, FieldMap};
use altcanton_model::value::{Value, ValueError};
use altcanton_model::transaction::{Action, Create, Exercise, Fetch, Transaction};
use altcanton_model::{CodeRef, ContractId, NonEmpty, PackageId, PartyId, Salt, Seed};

/// Why a wire `Transaction` could not become a model `Transaction`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum CodecError {
    /// The bytes are not a well-formed protobuf message.
    Decode(prost::DecodeError),
    /// `seed` must be exactly 32 bytes. Carries the length that arrived.
    BadSeedLength(usize),
    /// A `oneof` or message field the model requires was not set. Carries the
    /// field's path, for example `Action.kind`.
    MissingField(&'static str),
    /// A required-authorizer set arrived empty. Carries the field's path, for
    /// example `Create.signatories`.
    EmptyPartySet(&'static str),
    /// A payload field name the store cannot hold, or two entries sharing one name.
    /// Carries the offending name.
    BadFieldName(String),
    /// A hash must be exactly 32 bytes. Carries the length that arrived.
    BadHashLength(usize),
    /// A rejection carried a code outside §7.2's closed set. Carries the string.
    UnknownReasonCode(String),
    /// A domain name `DomainId::new` refuses. Carries the name.
    BadDomain(String),
    /// A fixed-width `bytes` field of the wrong length: piece 3's member key
    /// (32) or topology signature (64). Carries the field's path and the length.
    BadLength { field: &'static str, len: usize },
    /// A topology op outside 1 (replace) and 2 (remove). Carries the number.
    UnknownOp(u32),
    /// A payload's canonical bytes the strict decoder refuses. Carries the field's path
    /// and why. Empty bytes land here too, since a payload holds at least its count, so a
    /// dropped field fails rather than decoding to an empty payload.
    BadPayload { field: &'static str, error: ValueError },
    /// A value a client's flat `FieldEntry` has no case for. Carries the field name.
    NotFlat(String),
    /// Piece 6: a host permission outside 1 to 3. Carries the number.
    UnknownPermission(u32),
    /// Piece 6: a hosting that names one participant twice. Carries the name.
    DuplicateHost(String),
    /// A ledger time outside SurrealDB's datetime range (the ledger time design,
    /// L2), which no store could record. Carries the field's path and the time.
    UnstorableLedgerTime { field: &'static str, micros: i64 },
}

impl std::fmt::Display for CodecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CodecError::Decode(e) => write!(f, "malformed protobuf: {e}"),
            CodecError::BadSeedLength(n) => write!(f, "seed is {n} bytes, expected 32"),
            CodecError::UnstorableLedgerTime { field, micros } =>
                write!(f, "{field} is {micros} µs, outside the range a store can hold"),
            CodecError::BadDomain(d) => write!(f, "{d:?} is not a domain id"),
            CodecError::MissingField(p) => write!(f, "required field {p} is not set"),
            CodecError::EmptyPartySet(path) => write!(f, "party set {path} must not be empty"),
            CodecError::BadFieldName(k) => write!(f, "payload field name `{k}` is empty or repeated"),
            CodecError::BadHashLength(n) => write!(f, "hash is {n} bytes, expected 32"),
            CodecError::UnknownReasonCode(c) => write!(f, "reason code `{c}` is not in the closed set"),
            CodecError::BadLength { field, len } => write!(f, "{field} is {len} bytes, which is not its width"),
            CodecError::UnknownOp(n) => write!(f, "topology op {n} is neither 1 (replace) nor 2 (remove)"),
            CodecError::BadPayload { field, error } => write!(f, "{field} is not a payload: {error}"),
            CodecError::NotFlat(k) => write!(f, "payload field `{k}` holds a value a flat FieldEntry cannot carry"),
            CodecError::UnknownPermission(n) => write!(f, "host permission {n} is not 1, 2 or 3"),
            CodecError::DuplicateHost(h) => write!(f, "host {h} is named twice"),
        }
    }
}

impl std::error::Error for CodecError {}

impl From<prost::DecodeError> for CodecError {
    fn from(e: prost::DecodeError) -> Self { CodecError::Decode(e) }
}

pub(crate) fn ps(v: &[PartyId]) -> Vec<String> { v.iter().map(|p| p.0.clone()).collect() }
pub(crate) fn sp(v: &[String]) -> Vec<PartyId> { v.iter().map(|s| PartyId(s.clone())).collect() }
pub(crate) fn sp_required(v: &[String], path: &'static str) -> Result<NonEmpty<PartyId>, CodecError> {
    NonEmpty::new(sp(v)).map_err(|_| CodecError::EmptyPartySet(path))
}

/// A payload's canonical bytes, for a ledger message's payload field.
pub fn args_to_bytes(fm: &FieldMap) -> Vec<u8> { canonical_bytes(fm) }

/// A payload from a ledger message's payload field, by the strict decoder. Every rule
/// `value::validate` holds is checked here, so a peer's payload meets the same rules a
/// guest's does.
pub fn args_from_bytes(b: &[u8], field: &'static str) -> Result<FieldMap, CodecError> {
    FieldMap::decode(b).map_err(|error| CodecError::BadPayload { field, error })
}

/// One flat value as a client's `FieldEntry` value, or `None` for a kind it lacks.
fn scalar_to_proto(s: &Value) -> Option<tx::Value> {
    let v = match s {
        Value::Int64(i) => tx::value::V::Int(*i),
        Value::Bool(b) => tx::value::V::Bool(*b),
        Value::Text(s) => tx::value::V::Str(s.clone()),
        Value::List(items) => tx::value::V::List(tx::ValueList {
            items: items.iter().map(scalar_to_proto).collect::<Option<_>>()?,
        }),
        Value::Timestamp(t) => tx::value::V::Timestamp(*t),
        _ => return None,
    };
    Some(tx::Value { v: Some(v) })
}

fn proto_to_scalar(v: &tx::Value) -> Result<Value, CodecError> {
    Ok(match v.v.as_ref().ok_or(CodecError::MissingField("Value.v"))? {
        tx::value::V::Int(i) => Value::Int64(*i),
        tx::value::V::Bool(b) => Value::Bool(*b),
        tx::value::V::Str(s) => Value::Text(s.clone()),
        tx::value::V::List(l) => {
            Value::List(l.items.iter().map(proto_to_scalar).collect::<Result<_, _>>()?)
        }
        tx::value::V::Timestamp(t) => Value::Timestamp(*t),
    })
}

/// For a client building a `SubmitCommandsRequest`: `create_args` and `exercise_args`
/// hand it `Vec<Leaf>`, which becomes a `FieldMap`, which becomes this. A client's
/// command stays flat, so a value outside the flat kinds is refused, naming its field.
pub fn args_to_proto(fm: &FieldMap) -> Result<Vec<tx::FieldEntry>, CodecError> {
    fm.0.iter()
        .map(|(k, s)| Ok(tx::FieldEntry {
            key: k.clone(),
            value: Some(scalar_to_proto(s).ok_or_else(|| CodecError::NotFlat(k.clone()))?),
        }))
        .collect()
}

// Fallible: `FieldEntry.value` and `Value.v` are both optional on the wire, and proto3
// cannot make either required. Only a client's command arrives this way now; a peer's
// payload is canonical bytes, decoded by `args_from_bytes`.
//
// An **empty** or **repeated** name is refused here. A repeated one would silently
// overwrite, because the field map is a `BTreeMap`, and the payload would then hold fewer
// fields than the message listed. The name rule itself (an identifier) and the value
// rules are `value::validate`'s, which the interpreter runs on every command.
/// The 3c submission service decodes a client's arguments with it. The submission
/// service then runs the interpreter, whose command entry points apply
/// `value::validate` through `check_field_map`.
pub fn proto_to_args(entries: &[tx::FieldEntry]) -> Result<FieldMap, CodecError> {
    let mut m = std::collections::BTreeMap::new();
    for e in entries {
        if e.key.is_empty() {
            return Err(CodecError::BadFieldName(e.key.clone()));
        }
        let v = e.value.as_ref().ok_or(CodecError::MissingField("FieldEntry.value"))?;
        if m.insert(e.key.clone(), proto_to_scalar(v)?).is_some() {
            return Err(CodecError::BadFieldName(e.key.clone()));
        }
    }
    Ok(FieldMap(m))
}

/// A package id is exactly 32 bytes, so a dropped field fails here rather than
/// decoding to some default package.
pub(crate) fn package_of(b: &[u8], field: &'static str) -> Result<PackageId, CodecError> {
    let a: [u8; 32] = b.try_into().map_err(|_| CodecError::BadLength { field, len: b.len() })?;
    Ok(PackageId(a))
}

/// A salt is exactly 32 bytes, so a dropped field fails here, as a package id's does.
pub(crate) fn salt_of(b: &[u8], field: &'static str) -> Result<Salt, CodecError> {
    let a: [u8; 32] = b.try_into().map_err(|_| CodecError::BadLength { field, len: b.len() })?;
    Ok(Salt(a))
}

/// A creation time a store can record (the ledger time design, L3), the range a
/// ledger time keeps. **A dropped field decodes to 0, a valid time**, so only a
/// fixture with another value shows that one survives the wire.
pub(crate) fn created_at_of(micros: i64, field: &'static str) -> Result<i64, CodecError> {
    if altcanton_model::value::timestamp_is_storable(micros) { Ok(micros) }
    else { Err(CodecError::UnstorableLedgerTime { field, micros }) }
}

fn action_to_proto(a: &Action) -> tx::Action {
    let kind = match a {
        Action::Create(c) => tx::action::Kind::Create(tx::Create {
            contract_id: c.contract_id.0.clone(),
            code_ref: Some(tx::CodeRef {
                module: c.code_ref.module.clone(),
                name: c.code_ref.name.clone(),
            }),
            signatories: ps(&c.signatories),
            observers: ps(&c.observers),
            package: c.package.0.to_vec(),
            arguments: args_to_bytes(&c.arguments),
            salt: c.salt.0.to_vec(),
            created_at: c.created_at,
        }),
        Action::Exercise(e) => tx::action::Kind::Exercise(tx::Exercise {
            target: e.target.0.clone(),
            choice: e.choice.clone(),
            actors: ps(&e.actors),
            choice_observers: ps(&e.choice_observers),
            argument: args_to_bytes(&e.argument),
            consuming: e.consuming,
            consequences: e.consequences.iter().map(action_to_proto).collect(),
        }),
        Action::Fetch(f) => tx::action::Kind::Fetch(tx::Fetch {
            target: f.target.0.clone(),
            actors: ps(&f.actors),
        }),
    };
    tx::Action { kind: Some(kind) }
}

fn proto_to_action(a: &tx::Action) -> Result<Action, CodecError> {
    Ok(match a.kind.as_ref().ok_or(CodecError::MissingField("Action.kind"))? {
        tx::action::Kind::Create(c) => Action::Create(Create { package: package_of(&c.package, "Create.package")?,
            contract_id: ContractId(c.contract_id.clone()),
            salt: salt_of(&c.salt, "Create.salt")?,
            created_at: created_at_of(c.created_at, "Create.created_at")?,
            code_ref: {
                let cr = c.code_ref.as_ref().ok_or(CodecError::MissingField("Create.code_ref"))?;
                CodeRef::new(cr.module.clone(), cr.name.clone())
            },
            signatories: sp_required(&c.signatories, "Create.signatories")?,
            observers: sp(&c.observers),
            arguments: args_from_bytes(&c.arguments, "Create.arguments")?,
        }),
        tx::action::Kind::Exercise(e) => Action::Exercise(Exercise {
            target: ContractId(e.target.clone()),
            choice: e.choice.clone(),
            actors: sp_required(&e.actors, "Exercise.actors")?,
            choice_observers: sp(&e.choice_observers),
            argument: args_from_bytes(&e.argument, "Exercise.argument")?,
            consuming: e.consuming,
            consequences: e.consequences.iter().map(proto_to_action).collect::<Result<_, _>>()?,
        }),
        tx::action::Kind::Fetch(f) => Action::Fetch(Fetch {
            target: ContractId(f.target.clone()),
            actors: sp_required(&f.actors, "Fetch.actors")?,
        }),
    })
}

pub fn encode(t: &Transaction) -> tx::Transaction {
    tx::Transaction {
        seed: t.seed.0.to_vec(),
        submitters: ps(&t.submitters),
        roots: t.roots.iter().map(action_to_proto).collect(),
    }
}

pub fn decode(p: &tx::Transaction) -> Result<Transaction, CodecError> {
    let seed: [u8; 32] = p.seed.as_slice().try_into()
        .map_err(|_| CodecError::BadSeedLength(p.seed.len()))?;
    Ok(Transaction {
        seed: Seed(seed),
        submitters: sp(&p.submitters),
        roots: p.roots.iter().map(proto_to_action).collect::<Result<_, _>>()?,
    })
}

pub fn encode_bytes(t: &Transaction) -> Vec<u8> {
    use prost::Message;
    encode(t).encode_to_vec()
}
pub fn decode_bytes(b: &[u8]) -> Result<Transaction, CodecError> {
    use prost::Message;
    decode(&tx::Transaction::decode(b)?)
}
