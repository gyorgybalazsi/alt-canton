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
use altcanton_model::arena::{self, Node};
use altcanton_model::fieldmap::{canonical_bytes, FieldMap};
use altcanton_model::value::{Value, ValueError};
use altcanton_model::transaction::{Action, Create, Exercise, Fetch, InterfaceRef, Transaction};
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
    /// A fixed-width `bytes` field of the wrong length, such as a hash. A key's or a
    /// signature's length is its scheme's (#285). Carries the field's path and the length.
    BadLength { field: &'static str, len: usize },
    /// A topology op outside 1 (replace) and 2 (remove). Carries the number.
    UnknownOp(u32),
    /// A payload's canonical bytes the strict decoder refuses. Carries the field's path
    /// and why. Empty bytes land here too, since a payload holds at least its count, so a
    /// dropped field fails rather than decoding to an empty payload.
    BadPayload { field: &'static str, error: ValueError },
    /// A client's value arena the participant refuses: a node with no kind, a numeric whose
    /// mantissa is not an integer, or a shape `altcanton_model::arena` refuses. Carries the
    /// field name and why.
    BadValue { field: String, error: String },
    /// Piece 6: a host permission outside 1 to 3. Carries the number.
    UnknownPermission(u32),
    /// Piece 6: a hosting that names one participant twice. Carries the name.
    DuplicateHost(String),
    /// A ledger time outside SurrealDB's datetime range (the ledger time design,
    /// L2), which no store could record. Carries the field's path and the time.
    UnstorableLedgerTime { field: &'static str, micros: i64 },
    /// A key's or a signature's scheme tag that names no scheme, 0 included
    /// (#285 A1). Carries the field's path and the tag.
    UnknownScheme { field: &'static str, tag: u32 },
    /// A domain's signing schemes name one scheme twice (#306, A3).
    DuplicateScheme { tag: u32 },
    /// A party's key set names one key twice (#306, A4b). Carries the party.
    DuplicatePartyKey(String),
    /// A version that is not dot-separated non-negative integers in their one spelling (the
    /// smart contract upgrading design, U1). A dropped field reads as empty and lands here.
    BadVersion { field: &'static str, value: String },
    /// A `ContractBlob` of a version this build does not read (#316, D1). A dropped field
    /// reads as 0 and lands here. Carries the version.
    UnknownBlobVersion(u32),
    /// A `ContractBlob` whose bytes are not the one encoding of what they decode to: an
    /// unknown field, or a field repeated or out of order (#316).
    NonCanonicalBlob,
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
            CodecError::BadValue { field, error } => write!(f, "payload field `{field}` is not a value: {error}"),
            CodecError::UnknownPermission(n) => write!(f, "host permission {n} is not 1, 2 or 3"),
            CodecError::DuplicateHost(h) => write!(f, "host {h} is named twice"),
            CodecError::DuplicatePartyKey(p) => write!(f, "party {p}'s key set names one key twice"),
            CodecError::UnknownScheme { field, tag } => write!(f, "{field} names scheme {tag}, which is no signing scheme"),
            CodecError::DuplicateScheme { tag } => write!(f, "the domain's signing schemes name scheme {tag} twice"),
            CodecError::BadVersion { field, value } => write!(f, "{field} is {value:?}, which is not a version"),
            CodecError::UnknownBlobVersion(v) => write!(f, "contract blob version {v} is not 1"),
            CodecError::NonCanonicalBlob => write!(f, "contract blob is not in its one encoding"),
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

fn node_to_proto(n: Node) -> tx::ValueNode {
    use tx::value_node::Kind as K;
    let entries = |es: Vec<(String, u32)>| tx::ValueEntries {
        entries: es.into_iter().map(|(key, child)| tx::ValueEntry { key, child }).collect(),
    };
    let kind = match n {
        Node::Unit => K::Unit(tx::ValueUnit {}),
        Node::Bool(b) => K::Bool(b),
        Node::Int64(x) => K::Int64(x),
        Node::Numeric { mantissa, scale } => K::Numeric(tx::ValueNumeric {
            mantissa: mantissa.to_string(), scale: scale as u32,
        }),
        Node::Text(t) => K::Text(t),
        Node::Timestamp(t) => K::Timestamp(t),
        Node::Date(d) => K::Date(d),
        Node::Party(p) => K::Party(p),
        Node::ContractId(c) => K::ContractId(c),
        Node::List(children) => K::List(tx::ValueChildren { children }),
        Node::Optional(child) => K::Optional(tx::ValueOptional { child }),
        Node::TextMap(es) => K::TextMap(entries(es)),
        Node::GenMap(ps) => K::GenMap(tx::ValuePairs {
            pairs: ps.into_iter().map(|(key, value)| tx::ValuePair { key, value }).collect(),
        }),
        Node::Record(es) => K::Record(entries(es)),
        Node::Variant(name, child) => K::Variant(tx::ValueConstructor { name, child }),
        Node::Enum(c) => K::Enum(c),
    };
    tx::ValueNode { kind: Some(kind) }
}

fn node_from_proto(n: &tx::ValueNode) -> Result<Node, String> {
    use tx::value_node::Kind as K;
    let entries = |es: &tx::ValueEntries| es.entries.iter().map(|e| (e.key.clone(), e.child)).collect();
    Ok(match n.kind.as_ref().ok_or("a node with no kind")? {
        K::Unit(_) => Node::Unit,
        K::Bool(b) => Node::Bool(*b),
        K::Int64(x) => Node::Int64(*x),
        K::Numeric(n) => Node::Numeric {
            mantissa: n.mantissa.parse::<i128>()
                .map_err(|_| format!("numeric mantissa {:?} is not an integer", n.mantissa))?,
            scale: u8::try_from(n.scale).map_err(|_| format!("numeric scale {} is too large", n.scale))?,
        },
        K::Text(t) => Node::Text(t.clone()),
        K::Timestamp(t) => Node::Timestamp(*t),
        K::Date(d) => Node::Date(*d),
        K::Party(p) => Node::Party(p.clone()),
        K::ContractId(c) => Node::ContractId(c.clone()),
        K::List(l) => Node::List(l.children.clone()),
        K::Optional(o) => Node::Optional(o.child),
        K::TextMap(es) => Node::TextMap(entries(es)),
        K::GenMap(ps) => Node::GenMap(ps.pairs.iter().map(|p| (p.key, p.value)).collect()),
        K::Record(es) => Node::Record(entries(es)),
        K::Variant(c) => Node::Variant(c.name.clone(), c.child),
        K::Enum(c) => Node::Enum(c.clone()),
    })
}

/// One value as a client's arena.
pub fn value_to_proto(v: &Value) -> tx::Value {
    tx::Value { nodes: arena::to_arena(v).into_iter().map(node_to_proto).collect() }
}

/// One value from a client's arena, with the arena's shape checks. The value rules are
/// `value::validate`'s, which the interpreter runs on every command.
pub fn value_from_proto(v: &tx::Value) -> Result<Value, String> {
    let nodes = v.nodes.iter().map(node_from_proto).collect::<Result<Vec<_>, _>>()?;
    arena::from_arena(nodes).map_err(|e| e.to_string())
}

/// For a client building a `SubmitCommandsRequest`: `create_args` and `exercise_args`
/// hand it a guest type's fields, which become a `FieldMap`, which becomes this.
pub fn args_to_proto(fm: &FieldMap) -> Vec<tx::FieldEntry> {
    fm.0.iter()
        .map(|(k, v)| tx::FieldEntry { key: k.clone(), value: Some(value_to_proto(v)) })
        .collect()
}

// Fallible: `FieldEntry.value` and a node's kind are both optional on the wire, and proto3
// cannot make either required, and a value arena has a shape to check. Only a client's command arrives this way now; a peer's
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
        let v = value_from_proto(v)
            .map_err(|error| CodecError::BadValue { field: e.key.clone(), error })?;
        if m.insert(e.key.clone(), v).is_some() {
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

/// An action's interface (#264, I6). Absent on the wire is `None`; present, both its code ref
/// and its 32-byte package are required, so a dropped package fails here rather than decoding
/// to a default build.
pub(crate) fn interface_to_proto(i: &Option<InterfaceRef>) -> Option<tx::InterfaceRef> {
    i.as_ref().map(|i| tx::InterfaceRef {
        code_ref: Some(tx::CodeRef { module: i.code_ref.module.clone(), name: i.code_ref.name.clone() }),
        package: i.package.0.to_vec(),
    })
}

pub(crate) fn interface_of(p: &Option<tx::InterfaceRef>, code_ref_field: &'static str,
    package_field: &'static str) -> Result<Option<InterfaceRef>, CodecError> {
    let Some(p) = p else { return Ok(None) };
    let cr = p.code_ref.as_ref().ok_or(CodecError::MissingField(code_ref_field))?;
    Ok(Some(InterfaceRef {
        code_ref: CodeRef::new(cr.module.clone(), cr.name.clone()),
        package: package_of(&p.package, package_field)?,
    }))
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
            interface: interface_to_proto(&e.interface),
        }),
        Action::Fetch(f) => tx::action::Kind::Fetch(tx::Fetch {
            target: f.target.0.clone(),
            actors: ps(&f.actors),
            interface: interface_to_proto(&f.interface),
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
            interface: interface_of(&e.interface, "Exercise.interface.code_ref",
                "Exercise.interface.package")?,
        }),
        tx::action::Kind::Fetch(f) => Action::Fetch(Fetch {
            target: ContractId(f.target.clone()),
            actors: sp_required(&f.actors, "Fetch.actors")?,
            interface: interface_of(&f.interface, "Fetch.interface.code_ref", "Fetch.interface.package")?,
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
