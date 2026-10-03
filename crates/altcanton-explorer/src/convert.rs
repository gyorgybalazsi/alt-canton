//! The store's values in the explorer's JSON, and the explorer's arguments in the ledger's.

use altcanton_explorer_api::{Arg, ArgValue, Edge, Graph, Node, NodeKind, Prop};
use altcanton_model::{FieldMap, Scalar};
use altcanton_view::StoreGraph;
use neo4rs::BoltType;

/// The store's graph as the UI reads it. **A node whose labels name no [`NodeKind`] is dropped**,
/// with every edge that touches it, though `store_graph` returns none today.
pub fn graph(g: StoreGraph) -> Graph {
    let mut nodes = Vec::with_capacity(g.nodes.len());
    for n in g.nodes {
        let Some(kind) = n.labels.iter().find_map(|l| NodeKind::from_label(l)) else { continue };
        let props = n.props.iter().filter_map(|(k, v)| prop(v).map(|p| (k.clone(), p))).collect();
        nodes.push(Node { id: n.id, kind, props });
    }
    let ids: std::collections::HashSet<&str> = nodes.iter().map(|n| n.id.as_str()).collect();
    let edges = g.edges.into_iter()
        .filter(|e| ids.contains(e.from.as_str()) && ids.contains(e.to.as_str()))
        .map(|e| Edge { from: e.from, to: e.to, kind: e.kind, index: e.index })
        .collect();
    Graph { nodes, edges }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// One property. `None` for a null, which Neo4j never stores but a projection can return.
pub fn prop(v: &BoltType) -> Option<Prop> {
    use BoltType as B;
    Some(match v {
        B::Null(_) => return None,
        B::Integer(i) => Prop::Int(i.value),
        B::Float(f) => Prop::Float(f.value),
        B::Boolean(b) => Prop::Bool(b.value),
        B::String(s) => Prop::Str(s.value.clone()),
        B::Bytes(b) => Prop::Bytes(hex(&b.value)),
        B::List(l) => Prop::List(l.value.iter().filter_map(prop).collect()),
        B::DateTime(dt) => {
            let fixed: Result<chrono::DateTime<chrono::FixedOffset>, _> = dt.try_into();
            match fixed {
                Ok(t) => Prop::Time(t.to_rfc3339()),
                Err(_) => Prop::Str(format!("{dt:?}")),
            }
        }
        // No writer stores any other type. Shown rather than dropped, so a surprise is visible.
        other => Prop::Str(format!("{other:?}")),
    })
}

/// A client's arguments as the payload the participant interprets. A party and a contract id are
/// text on the ledger, so the UI sends both as [`ArgValue::Text`]. **A later duplicate name
/// replaces an earlier one**; the UI builds each name once.
pub fn field_map(args: &[Arg]) -> FieldMap {
    FieldMap(args.iter().map(|a| {
        let v = match &a.value {
            ArgValue::Int(i) => Scalar::Int(*i),
            ArgValue::Bool(b) => Scalar::Bool(*b),
            ArgValue::Text(s) => Scalar::Str(s.clone()),
            ArgValue::Timestamp(t) => Scalar::Timestamp(*t),
        };
        (a.name.clone(), v)
    }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use altcanton_view::{StoreEdge, StoreNode};
    use std::collections::HashMap;

    fn node(id: &str, labels: &[&str], props: &[(&str, BoltType)]) -> StoreNode {
        StoreNode {
            id: id.into(),
            labels: labels.iter().map(|s| s.to_string()).collect(),
            props: props.iter().map(|(k, v)| (k.to_string(), v.clone())).collect::<HashMap<_, _>>(),
        }
    }

    fn edge(from: &str, to: &str, kind: &str) -> StoreEdge {
        StoreEdge { from: from.into(), to: to.into(), kind: kind.into(), index: None }
    }

    #[test]
    fn a_node_of_no_known_kind_is_dropped_with_its_edges() {
        let g = graph(StoreGraph {
            nodes: vec![
                node("1", &["Created"], &[("contract_id", "c1".into()), ("amount", 7i64.into())]),
                node("2", &["Counter"], &[]),
                node("3", &["Party"], &[("party_id", "alice::12".into())]),
            ],
            edges: vec![edge("1", "3", "SIGNATORY"), edge("2", "3", "SIGNATORY")],
        });
        assert_eq!(g.nodes.iter().map(|n| n.kind).collect::<Vec<_>>(), [NodeKind::Created, NodeKind::Party]);
        assert_eq!(g.edges.len(), 1);
        assert_eq!(g.edges[0].kind, "SIGNATORY");
        assert_eq!(g.nodes[0].props["amount"], Prop::Int(7));
        assert_eq!(g.nodes[0].str_prop("contract_id"), Some("c1"));
    }

    #[test]
    fn bytes_read_as_hex_and_a_null_is_absent() {
        assert_eq!(prop(&BoltType::Bytes(neo4rs::BoltBytes::new(vec![0, 0xab, 0x10].into()))),
            Some(Prop::Bytes("00ab10".into())));
        assert_eq!(prop(&BoltType::Null(neo4rs::BoltNull)), None);
        assert_eq!(prop(&BoltType::from(vec![BoltType::from(1i64), BoltType::from(true)])),
            Some(Prop::List(vec![Prop::Int(1), Prop::Bool(true)])));
    }

    #[test]
    fn every_argument_kind_reaches_the_payload() {
        let fm = field_map(&[
            Arg { name: "n".into(), value: ArgValue::Int(-3) },
            Arg { name: "b".into(), value: ArgValue::Bool(true) },
            Arg { name: "to".into(), value: ArgValue::Text("bob::ff".into()) },
            Arg { name: "at".into(), value: ArgValue::Timestamp(1_700_000_000_000_000) },
        ]);
        assert_eq!(fm.0["n"], Scalar::Int(-3));
        assert_eq!(fm.0["b"], Scalar::Bool(true));
        assert_eq!(fm.0["to"], Scalar::Str("bob::ff".into()));
        assert_eq!(fm.0["at"], Scalar::Timestamp(1_700_000_000_000_000));
    }
}
