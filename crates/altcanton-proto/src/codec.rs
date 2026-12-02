//! Model <-> proto conversion for the wire `Transaction`. A contract argument is
//! already a flat field map, so it maps straight across, entry by entry.
//!
//! Encoding is infallible. It returned a `Result` only because lowering JSON could
//! reject a float or an oversized integer, and the payload traits now reject both at
//! compile time. Decoding stays fallible: it takes bytes off the sequencer stream.
//!
//! Decoding takes bytes straight off the sequencer stream, so every message here
//! is untrusted. proto3 makes each `oneof` and each message field optional on the
//! wire, and it cannot constrain the length of `bytes`. Decoding therefore
//! reports a `CodecError` instead of trusting the sender.

use crate::transaction as tx;
use altcanton_model::fieldmap::{FieldMap, Scalar};
use altcanton_model::transaction::{Action, Create, Exercise, Fetch, Transaction};
use altcanton_model::{CodeRef, ContractId, NonEmpty, PackageId, PartyId, Seed};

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
}

impl std::fmt::Display for CodecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CodecError::Decode(e) => write!(f, "malformed protobuf: {e}"),
            CodecError::BadSeedLength(n) => write!(f, "seed is {n} bytes, expected 32"),
            CodecError::BadDomain(d) => write!(f, "{d:?} is not a domain id"),
            CodecError::MissingField(p) => write!(f, "required field {p} is not set"),
            CodecError::EmptyPartySet(path) => write!(f, "party set {path} must not be empty"),
            CodecError::BadFieldName(k) => write!(f, "payload field name `{k}` is empty or repeated"),
            CodecError::BadHashLength(n) => write!(f, "hash is {n} bytes, expected 32"),
            CodecError::UnknownReasonCode(c) => write!(f, "reason code `{c}` is not in the closed set"),
            CodecError::BadLength { field, len } => write!(f, "{field} is {len} bytes, which is not its width"),
            CodecError::UnknownOp(n) => write!(f, "topology op {n} is neither 1 (replace) nor 2 (remove)"),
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

fn scalar_to_proto(s: &Scalar) -> tx::Value {
    let v = match s {
        Scalar::Int(i) => tx::value::V::Int(*i),
        Scalar::Bool(b) => tx::value::V::Bool(*b),
        Scalar::Str(s) => tx::value::V::Str(s.clone()),
        Scalar::List(items) => {
            tx::value::V::List(tx::ValueList { items: items.iter().map(scalar_to_proto).collect() })
        }
        Scalar::Timestamp(t) => tx::value::V::Timestamp(*t),
    };
    tx::Value { v: Some(v) }
}

fn proto_to_scalar(v: &tx::Value) -> Result<Scalar, CodecError> {
    Ok(match v.v.as_ref().ok_or(CodecError::MissingField("Value.v"))? {
        tx::value::V::Int(i) => Scalar::Int(*i),
        tx::value::V::Bool(b) => Scalar::Bool(*b),
        tx::value::V::Str(s) => Scalar::Str(s.clone()),
        tx::value::V::List(l) => {
            Scalar::List(l.items.iter().map(proto_to_scalar).collect::<Result<_, _>>()?)
        }
        tx::value::V::Timestamp(t) => Scalar::Timestamp(*t),
    })
}

/// Also used by a client building a `SubmitCommandsRequest`: `create_args` and
/// `exercise_args` hand it `Vec<Leaf>`, which becomes a `FieldMap`, which becomes this.
pub fn args_to_proto(fm: &FieldMap) -> Vec<tx::FieldEntry> {
    fm.0.iter()
        .map(|(k, s)| tx::FieldEntry { key: k.clone(), value: Some(scalar_to_proto(s)) })
        .collect()
}

// Still fallible: `FieldEntry.value` and `Value.v` are both optional on the wire, and
// proto3 cannot make either required.
//
// **Two of the guest boundary's three leaf-name rules are enforced here too.** A guest's
// leaves are checked in `altcanton_execution::wire`; a peer's arrive through this function
// and were checked nowhere. Both faults are real:
//
// - An **empty** name, when the store was Neo4j, reached it as a property name and it
//   answered `Neo.ClientError.Schema.TokenNameError`. That is a store error, and a store error
//   stops the node — so one peer could halt every participant with one nameless field.
//   Measured then. SurrealDB keeps a payload as one object, and no one has measured what it
//   does with an empty key; the rule stays because the guest boundary enforces it too.
// - A **repeated** name silently overwrote, because the field map is a `BTreeMap`. The
//   decoded payload then held fewer fields than the message listed, with no error.
//
// The third rule, no dot, is deliberately **not** enforced here. A dotted property name was
// something Neo4j stored without complaint — measured — and SurrealDB binds the payload as one
// object, so a dotted key is an ordinary key there. A peer sending one is unusual
// rather than harmful. Flatness is a rule about what a guest may *build*, and tightening the
// wire beyond a measured harm is a protocol change, not a bug fix.
/// Also used by the 3c submission service, which decodes a client's arguments with it.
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
            arguments: args_to_proto(&c.arguments),
            package: c.package.0.to_vec(),
        }),
        Action::Exercise(e) => tx::action::Kind::Exercise(tx::Exercise {
            target: e.target.0.clone(),
            choice: e.choice.clone(),
            actors: ps(&e.actors),
            choice_observers: ps(&e.choice_observers),
            argument: args_to_proto(&e.argument),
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
            code_ref: {
                let cr = c.code_ref.as_ref().ok_or(CodecError::MissingField("Create.code_ref"))?;
                CodeRef::new(cr.module.clone(), cr.name.clone())
            },
            signatories: sp_required(&c.signatories, "Create.signatories")?,
            observers: sp(&c.observers),
            arguments: proto_to_args(&c.arguments)?,
        }),
        tx::action::Kind::Exercise(e) => Action::Exercise(Exercise {
            target: ContractId(e.target.clone()),
            choice: e.choice.clone(),
            actors: sp_required(&e.actors, "Exercise.actors")?,
            choice_observers: sp(&e.choice_observers),
            argument: proto_to_args(&e.argument)?,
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
