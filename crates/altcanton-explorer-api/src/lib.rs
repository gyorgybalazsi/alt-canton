//! The JSON the ledger explorer's bridge serves and its browser UI reads.
//!
//! **One crate for both ends.** `altcanton-explorer` serializes these types natively and
//! `explorer-ui` deserializes them in wasm32, so a renamed field breaks the build rather than the
//! page. The crate depends on serde and nothing else, because the browser build compiles it.
//!
//! The bridge reads one participant's store, so a [`Graph`] is that participant's projection of
//! the ledger, never the whole of it.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// One participant's store as a graph: every event node, transaction, reassignment, topology
/// transaction and party it holds, and the edges between them.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
}

/// What a node is. Each variant is one Neo4j label the stores write.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum NodeKind {
    Transaction,
    Created,
    Exercised,
    Fetched,
    Reassignment,
    Topology,
    Party,
}

impl NodeKind {
    pub const ALL: [NodeKind; 7] = [
        NodeKind::Transaction,
        NodeKind::Created,
        NodeKind::Exercised,
        NodeKind::Fetched,
        NodeKind::Reassignment,
        NodeKind::Topology,
        NodeKind::Party,
    ];

    /// The Neo4j label, which is also the name the UI shows.
    pub fn label(self) -> &'static str {
        match self {
            NodeKind::Transaction => "Transaction",
            NodeKind::Created => "Created",
            NodeKind::Exercised => "Exercised",
            NodeKind::Fetched => "Fetched",
            NodeKind::Reassignment => "Reassignment",
            NodeKind::Topology => "TopologyTransaction",
            NodeKind::Party => "Party",
        }
    }

    pub fn from_label(label: &str) -> Option<NodeKind> {
        NodeKind::ALL.into_iter().find(|k| k.label() == label)
    }
}

/// One node. `id` is the store's element id, stable for as long as the node exists.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Node {
    pub id: String,
    pub kind: NodeKind,
    /// Every property the store holds on the node, structural ones included.
    pub props: BTreeMap<String, Prop>,
}

impl Node {
    pub fn str_prop(&self, key: &str) -> Option<&str> {
        match self.props.get(key) {
            Some(Prop::Str(s)) => Some(s),
            _ => None,
        }
    }

    pub fn int_prop(&self, key: &str) -> Option<i64> {
        match self.props.get(key) {
            Some(Prop::Int(i)) => Some(*i),
            _ => None,
        }
    }
}

/// A property value. Byte strings arrive as lowercase hex, and datetimes as RFC 3339.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "t", content = "v")]
pub enum Prop {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
    Bytes(String),
    Time(String),
    List(Vec<Prop>),
}

impl std::fmt::Display for Prop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Prop::Int(i) => write!(f, "{i}"),
            Prop::Float(x) => write!(f, "{x}"),
            Prop::Bool(b) => write!(f, "{b}"),
            Prop::Str(s) | Prop::Time(s) => f.write_str(s),
            Prop::Bytes(h) => write!(f, "0x{h}"),
            Prop::List(items) => {
                f.write_str("[")?;
                for (i, it) in items.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    write!(f, "{it}")?;
                }
                f.write_str("]")
            }
        }
    }
}

/// One relationship, named by its Neo4j type: `ACTION`, `CONSEQUENCE`, `TARGET`, `CONSUMES`,
/// `SIGNATORY`, `OBSERVER`, `ACTED`, `CHOICE_OBSERVER`, `REQUESTED`, `UNASSIGNS`, `ASSIGNS`,
/// `HOSTS` or `KEYS`. `index` is set on `ACTION` and `CONSEQUENCE`, the child's position.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Edge {
    pub from: String,
    pub to: String,
    pub kind: String,
    pub index: Option<i64>,
}

/// What the bridge serves at `/api/info`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Info {
    /// The participant id the bridge was started for, which the UI matches against hosting
    /// transactions to say which parties this participant can act as.
    pub node: String,
    /// The participant's submission endpoint, for the header.
    pub participant: String,
}

/// A template and the choices a client can exercise on it.
///
/// **The catalog is a file, not a guest export.** The contract interface has no export that lists
/// a package's choices, so the bridge reads a catalog and checks every entry against the loaded
/// components at startup: a choice a component does not answer for is dropped, and one whose
/// consuming flag disagrees is dropped too.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct TemplateDesc {
    pub module: String,
    pub name: String,
    pub fields: Vec<FieldDesc>,
    pub choices: Vec<ChoiceDesc>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ChoiceDesc {
    pub name: String,
    pub consuming: bool,
    pub fields: Vec<FieldDesc>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct FieldDesc {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: FieldType,
}

/// A payload leaf's type as a client enters it. `Party` and `ContractId` travel as text; the
/// distinction lets the UI offer the parties and contracts it knows.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FieldType {
    Int,
    Bool,
    Text,
    Party,
    ContractId,
    Timestamp,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Catalog {
    pub templates: Vec<TemplateDesc>,
}

impl Catalog {
    pub fn template(&self, module: &str, name: &str) -> Option<&TemplateDesc> {
        self.templates.iter().find(|t| t.module == module && t.name == name)
    }
}

/// A choice exercise, submitted through the participant's `SubmitCommands`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ExerciseRequest {
    pub act_as: Vec<String>,
    pub contract_id: String,
    /// The target's template, which the participant compares against the contract's own.
    pub module: String,
    pub template: String,
    pub choice: String,
    pub args: Vec<Arg>,
}

/// A contract create, submitted through the participant's `SubmitCommands`. The explorer offers
/// it so that a ledger whose contracts are all archived still has something to exercise.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct CreateRequest {
    pub act_as: Vec<String>,
    pub module: String,
    pub template: String,
    pub args: Vec<Arg>,
    /// The domain to order on. Needed only when the participant orders on several.
    pub domain: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Arg {
    pub name: String,
    pub value: ArgValue,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "t", content = "v")]
pub enum ArgValue {
    Int(i64),
    Bool(bool),
    Text(String),
    /// Microseconds since the Unix epoch, UTC.
    Timestamp(i64),
}

/// The participant's answer to a create or an exercise, in `SubmitCommandsResponse`'s terms.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SubmitResponse {
    /// `APPLIED`, `REJECTED`, `SKIPPED` or `PARTIALLY_APPLIED`.
    pub outcome: String,
    pub reason: String,
    pub domain: String,
    pub sequence: u64,
    pub verdict_sequence: u64,
}

/// Who controls one choice on one contract, given the choice's argument. The bridge asks the
/// contract's own component, so the answer is the one the participant will check.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ControllersRequest {
    pub contract_id: String,
    pub choice: String,
    pub args: Vec<Arg>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ControllersResponse {
    pub parties: Vec<String>,
}

/// Every error the bridge answers with, at a non-2xx status.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ApiError {
    pub error: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_round_trips_through_its_label() {
        for k in NodeKind::ALL {
            assert_eq!(NodeKind::from_label(k.label()), Some(k));
        }
        assert_eq!(NodeKind::from_label("Counter"), None);
    }
}
