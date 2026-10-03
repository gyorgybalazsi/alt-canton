//! Everything the page computes from a graph, apart from drawing it: what each node is, which
//! nodes a filter keeps, where each one goes, and which parties this participant hosts.
//!
//! **Plain Rust with no Dioxus in it**, so `cargo test` runs it natively.

use altcanton_explorer_api::{Edge, Graph, Node, NodeKind};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The structural properties a `Created` node carries beside its payload. The participant's own
/// list is `altcanton_store::commit::RESERVED_CREATED`; the temporary names in it never survive a
/// commit, so they are left out here.
pub const STRUCTURAL: &[&str] = &[
    "contract_id", "template_module", "template_name", "offset", "domain", "reassignment_counter",
    "reassigned_to",
];

/// The edges that build a transaction's tree, from its root down.
const TREE: &[&str] = &["ACTION", "CONSEQUENCE", "ASSIGNS"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Active,
    Archived,
    InTransit,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Status::Active => "active",
            Status::Archived => "archived",
            Status::InTransit => "in transit",
        }
    }
}

/// What the page knows about one node beyond its properties.
#[derive(Clone, Debug, PartialEq)]
pub struct Facts {
    pub domain: Option<String>,
    pub offset: Option<i64>,
    /// The transaction, reassignment or topology transaction this node sits under, itself for a
    /// root. `None` for a party, and for an event node whose root this store does not hold.
    pub root: Option<usize>,
    pub depth: usize,
    /// The node's place in its root's preorder walk; 0 for the root.
    pub order: usize,
    /// `module:Name` of the template a contract is, or an exercise or fetch targets.
    pub template: Option<String>,
    /// Only on `Created`.
    pub status: Option<Status>,
    /// Every party joined to the node, and for a root every party joined to its tree.
    pub parties: BTreeSet<String>,
    pub title: String,
    pub subtitle: String,
}

/// A graph with its facts, and its edges indexed both ways.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Model {
    pub graph: Graph,
    pub facts: Vec<Facts>,
    pub by_id: HashMap<String, usize>,
    pub out: Vec<Vec<usize>>,
    pub inc: Vec<Vec<usize>>,
}

/// `alice::1220ab…` reads as `alice`. A party id is `name::fingerprint` (K12), and the name is
/// what a person recognises.
pub fn short_party(p: &str) -> &str {
    p.split_once("::").map(|(n, _)| n).unwrap_or(p)
}

/// The first `n` characters, with an ellipsis when cut.
pub fn ellipsize(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { format!("{}…", s.chars().take(n - 1).collect::<String>()) }
}

impl Model {
    pub fn new(graph: Graph) -> Model {
        let by_id: HashMap<String, usize> =
            graph.nodes.iter().enumerate().map(|(i, n)| (n.id.clone(), i)).collect();
        let mut out = vec![Vec::new(); graph.nodes.len()];
        let mut inc = vec![Vec::new(); graph.nodes.len()];
        for (e, edge) in graph.edges.iter().enumerate() {
            if let (Some(&a), Some(&b)) = (by_id.get(&edge.from), by_id.get(&edge.to)) {
                out[a].push(e);
                inc[b].push(e);
            }
        }
        // Children in their recorded position, so the preorder below is the transaction's own.
        for list in &mut out {
            list.sort_by_key(|&e| (graph.edges[e].index.unwrap_or(0), e));
        }
        let mut m = Model { facts: Vec::new(), graph, by_id, out, inc };
        m.facts = (0..m.graph.nodes.len()).map(|i| m.own_facts(i)).collect();
        m.walk_trees();
        m.lift_parties();
        m
    }

    pub fn node(&self, i: usize) -> &Node { &self.graph.nodes[i] }
    pub fn edge(&self, e: usize) -> &Edge { &self.graph.edges[e] }

    /// The nodes `i` points at over edges of `kind`.
    pub fn targets<'a>(&'a self, i: usize, kind: &'a str) -> impl Iterator<Item = usize> + 'a {
        self.out[i].iter().filter(move |&&e| self.edge(e).kind == kind).map(|&e| self.by_id[&self.edge(e).to])
    }

    /// The nodes pointing at `i` over edges of `kind`.
    pub fn sources<'a>(&'a self, i: usize, kind: &'a str) -> impl Iterator<Item = usize> + 'a {
        self.inc[i].iter().filter(move |&&e| self.edge(e).kind == kind).map(|&e| self.by_id[&self.edge(e).from])
    }

    fn template_of(&self, i: usize) -> Option<String> {
        let n = self.node(i);
        Some(format!("{}:{}", n.str_prop("template_module")?, n.str_prop("template_name")?))
    }

    fn own_facts(&self, i: usize) -> Facts {
        let n = self.node(i);
        let party_edges: BTreeSet<String> = self.out[i].iter().chain(&self.inc[i])
            .filter_map(|&e| {
                let edge = self.edge(e);
                let other = if edge.from == n.id { &edge.to } else { &edge.from };
                let o = self.node(self.by_id[other]);
                (o.kind == NodeKind::Party).then(|| o.str_prop("party_id").map(str::to_string)).flatten()
            })
            .collect();
        let mut f = Facts {
            domain: n.str_prop("domain").map(str::to_string),
            offset: n.int_prop("offset"),
            root: None,
            depth: 0,
            order: 0,
            template: None,
            status: None,
            parties: party_edges,
            title: n.kind.label().to_string(),
            subtitle: String::new(),
        };
        match n.kind {
            NodeKind::Transaction => {
                f.title = format!("Tx {}", f.offset.unwrap_or(-1));
                let by: Vec<&str> = self.sources(i, "REQUESTED")
                    .filter_map(|p| self.node(p).str_prop("party_id")).map(short_party).collect();
                f.subtitle = if by.is_empty() { String::new() } else { format!("by {}", by.join(", ")) };
            }
            NodeKind::Reassignment => {
                f.title = format!("{} {}", n.str_prop("kind").unwrap_or("reassign"), f.offset.unwrap_or(-1));
                f.subtitle = f.domain.clone().unwrap_or_default();
            }
            NodeKind::Created => {
                f.template = self.template_of(i);
                f.status = Some(if self.sources(i, "CONSUMES").next().is_some() {
                    Status::Archived
                } else if n.props.contains_key("reassigned_to") {
                    Status::InTransit
                } else {
                    Status::Active
                });
                f.title = n.str_prop("template_name").unwrap_or("Created").to_string();
                f.subtitle = ellipsize(n.str_prop("contract_id").unwrap_or(""), 14);
            }
            NodeKind::Exercised | NodeKind::Fetched => {
                f.template = self.targets(i, "TARGET").next().and_then(|t| self.template_of(t));
                f.title = match n.kind {
                    NodeKind::Exercised => n.str_prop("choice_name").unwrap_or("Exercised").to_string(),
                    _ => "Fetch".to_string(),
                };
                f.subtitle = match (&f.template, n.kind) {
                    (Some(t), _) => t.clone(),
                    (None, _) => "target not held".to_string(),
                };
            }
            NodeKind::Topology => {
                let mapping = n.str_prop("mapping").unwrap_or("?");
                f.title = format!("{} {}", n.str_prop("op").unwrap_or("?"), mapping);
                if let Some(p) = n.str_prop("party") {
                    f.parties.insert(p.to_string());
                }
                f.subtitle = match mapping {
                    "hosting" => format!("{} @ {}", short_party(n.str_prop("party").unwrap_or("")),
                        n.str_prop("participant").unwrap_or("")),
                    "party_key" => short_party(n.str_prop("party").unwrap_or("")).to_string(),
                    _ => n.str_prop("member_id").unwrap_or("").to_string(),
                };
            }
            NodeKind::Party => {
                let p = n.str_prop("party_id").unwrap_or("").to_string();
                f.title = short_party(&p).to_string();
                f.subtitle = ellipsize(p.split_once("::").map(|(_, fp)| fp).unwrap_or(""), 14);
                f.parties = BTreeSet::from([p]);
            }
        }
        f
    }

    /// Place every event node under its root, depth first in recorded order.
    fn walk_trees(&mut self) {
        let roots: Vec<usize> = (0..self.graph.nodes.len())
            .filter(|&i| matches!(self.node(i).kind,
                NodeKind::Transaction | NodeKind::Reassignment | NodeKind::Topology))
            .collect();
        for r in roots {
            self.facts[r].root = Some(r);
            let mut order = 0;
            let mut stack: Vec<(usize, usize)> = self.children(r).into_iter().rev().map(|c| (c, 1)).collect();
            while let Some((i, depth)) = stack.pop() {
                // A contract a reassignment assigns already has a root when it was created here;
                // the creating transaction keeps it.
                if self.facts[i].root.is_some() {
                    continue;
                }
                order += 1;
                let domain = self.facts[r].domain.clone();
                let offset = self.facts[r].offset;
                let f = &mut self.facts[i];
                f.root = Some(r);
                f.depth = depth;
                f.order = order;
                f.domain = f.domain.clone().or(domain);
                f.offset = f.offset.or(offset);
                for c in self.children(i).into_iter().rev() {
                    stack.push((c, depth + 1));
                }
            }
        }
    }

    fn children(&self, i: usize) -> Vec<usize> {
        self.out[i].iter().filter(|&&e| TREE.contains(&self.edge(e).kind.as_str()))
            .map(|&e| self.by_id[&self.edge(e).to]).collect()
    }

    /// A root's parties are its whole tree's, so filtering by party keeps the transaction.
    fn lift_parties(&mut self) {
        for i in 0..self.facts.len() {
            if let Some(r) = self.facts[i].root && r != i {
                let ps = self.facts[i].parties.clone();
                self.facts[r].parties.extend(ps);
            }
        }
    }

    /// Every domain the graph names, sorted.
    pub fn domains(&self) -> BTreeSet<String> {
        self.facts.iter().filter_map(|f| f.domain.clone()).collect()
    }

    /// Every party the graph names, sorted.
    pub fn parties(&self) -> BTreeSet<String> {
        self.facts.iter().flat_map(|f| f.parties.iter().cloned()).collect()
    }

    /// Every template the graph names, sorted.
    pub fn templates(&self) -> BTreeSet<String> {
        self.facts.iter().filter_map(|f| f.template.clone()).collect()
    }

    /// The active contracts, for a contract-id argument.
    pub fn active_contracts(&self) -> Vec<(String, String)> {
        (0..self.facts.len())
            .filter(|&i| self.facts[i].status == Some(Status::Active))
            .filter_map(|i| Some((self.node(i).str_prop("contract_id")?.to_string(),
                self.facts[i].template.clone().unwrap_or_default())))
            .collect()
    }

    /// The parties hosted on `participant`, on any domain, by folding every hosting transaction in
    /// the order the store records them.
    pub fn hosted_by(&self, participant: &str) -> BTreeSet<String> {
        let mut hostings: Vec<usize> = (0..self.graph.nodes.len())
            .filter(|&i| self.node(i).kind == NodeKind::Topology && self.node(i).str_prop("mapping") == Some("hosting"))
            .collect();
        hostings.sort_by_key(|&i| {
            let n = self.node(i);
            (n.str_prop("domain").unwrap_or("").to_string(), n.int_prop("offset"), n.int_prop("position"))
        });
        let mut live: BTreeMap<(String, String), String> = BTreeMap::new();
        for i in hostings {
            let n = self.node(i);
            let (Some(party), Some(host)) = (n.str_prop("party"), n.str_prop("participant")) else { continue };
            let key = (n.str_prop("domain").unwrap_or("").to_string(), party.to_string());
            match n.str_prop("op") {
                Some("remove") => { live.remove(&key); }
                _ => { live.insert(key, host.to_string()); }
            }
        }
        live.into_iter().filter(|(_, h)| h == participant).map(|((_, p), _)| p).collect()
    }

    /// The parties with a live key of their own (piece 5's K4), whose wallet signs for them.
    pub fn external(&self) -> BTreeSet<String> {
        let mut keys: Vec<usize> = (0..self.graph.nodes.len())
            .filter(|&i| self.node(i).kind == NodeKind::Topology && self.node(i).str_prop("mapping") == Some("party_key"))
            .collect();
        keys.sort_by_key(|&i| {
            let n = self.node(i);
            (n.str_prop("domain").unwrap_or("").to_string(), n.int_prop("offset"), n.int_prop("position"))
        });
        let mut live = BTreeMap::new();
        for i in keys {
            let n = self.node(i);
            let Some(party) = n.str_prop("party") else { continue };
            let key = (n.str_prop("domain").unwrap_or("").to_string(), party.to_string());
            match n.str_prop("op") {
                Some("remove") => { live.remove(&key); }
                _ => { live.insert(key, ()); }
            }
        }
        live.into_keys().map(|(_, p)| p).collect()
    }

    /// A contract's payload: its properties without the structural ones.
    pub fn payload(&self, i: usize) -> Vec<(String, String)> {
        self.node(i).props.iter().filter(|(k, _)| !STRUCTURAL.contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.to_string())).collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusFilter { All, Active, Archived }

/// What the sidebar asks for. **An empty set of domains means every domain.**
#[derive(Clone, Debug, PartialEq)]
pub struct Filters {
    pub kinds: BTreeSet<NodeKind>,
    pub domains: BTreeSet<String>,
    pub party: Option<String>,
    pub template: Option<String>,
    pub status: StatusFilter,
    pub search: String,
}

impl Default for Filters {
    fn default() -> Filters {
        Filters {
            // Parties join most nodes, so they start hidden; the sidebar turns them on.
            kinds: NodeKind::ALL.into_iter().filter(|k| *k != NodeKind::Party).collect(),
            domains: BTreeSet::new(),
            party: None,
            template: None,
            status: StatusFilter::All,
            search: String::new(),
        }
    }
}

impl Filters {
    /// Whether anything narrows the graph beyond the kinds and the domains.
    fn narrows(&self) -> bool {
        self.party.is_some() || self.template.is_some() || self.status != StatusFilter::All
            || !self.search.trim().is_empty()
    }
}

/// Which nodes `filters` keeps.
///
/// **A transaction or a reassignment stays while anything under it does**, so a matching event
/// never loses the root that says where it sits. A narrowing filter removes a root whose tree
/// holds nothing it matches.
pub fn visible(m: &Model, filters: &Filters) -> Vec<bool> {
    let needle = filters.search.trim().to_lowercase();
    let own = |i: usize| -> bool {
        let n = m.node(i);
        let f = &m.facts[i];
        if !filters.kinds.contains(&n.kind) {
            return false;
        }
        if !filters.domains.is_empty() && n.kind != NodeKind::Party
            && !f.domain.as_ref().is_some_and(|d| filters.domains.contains(d))
        {
            return false;
        }
        if let Some(p) = &filters.party && !f.parties.contains(p) {
            return false;
        }
        if let Some(t) = &filters.template {
            if matches!(n.kind, NodeKind::Created | NodeKind::Exercised | NodeKind::Fetched)
                && f.template.as_ref() != Some(t)
            {
                return false;
            }
            if matches!(n.kind, NodeKind::Topology | NodeKind::Party) {
                return false;
            }
        }
        match (filters.status, f.status) {
            (StatusFilter::Active, Some(s)) if s != Status::Active => return false,
            (StatusFilter::Archived, Some(s)) if s != Status::Archived => return false,
            (StatusFilter::Active | StatusFilter::Archived, None) if n.kind != NodeKind::Transaction
                && n.kind != NodeKind::Reassignment => return false,
            _ => {}
        }
        if !needle.is_empty() {
            let hay = std::iter::once(f.title.clone()).chain(std::iter::once(f.subtitle.clone()))
                .chain(f.template.clone())
                .chain(f.parties.iter().cloned())
                .chain(n.props.values().map(|v| v.to_string()))
                .collect::<Vec<_>>().join("\n").to_lowercase();
            if !hay.contains(&needle) {
                return false;
            }
        }
        true
    };
    let mut keep: Vec<bool> = (0..m.graph.nodes.len()).map(own).collect();
    let structural = |i: usize| matches!(m.node(i).kind, NodeKind::Transaction | NodeKind::Reassignment);
    // A narrowing filter keeps a root only through its tree.
    if filters.narrows() {
        for (i, k) in keep.iter_mut().enumerate() {
            if structural(i) {
                *k = false;
            }
        }
    }
    for i in 0..keep.len() {
        if keep[i] && let Some(r) = m.facts[i].root
            && r != i && structural(r) && filters.kinds.contains(&m.node(r).kind)
        {
            keep[r] = true;
        }
    }
    keep
}

pub const NODE_W: f64 = 168.0;
pub const NODE_H: f64 = 40.0;
const INDENT: f64 = 22.0;
const ROW_H: f64 = 56.0;
const COL_GAP: f64 = 40.0;
const DOMAIN_GAP: f64 = 70.0;
const TOP: f64 = 40.0;

/// Where the visible nodes go, and the domain bands' headers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    /// The top-left corner of each node, `None` when hidden.
    pub pos: Vec<Option<(f64, f64)>>,
    /// Each domain's name and where its first band starts.
    pub bands: Vec<(String, f64, f64)>,
    pub width: f64,
    pub height: f64,
}

const LINE_GAP: f64 = 60.0;

/// One column per transaction, reassignment or run of topology transactions, left to right in
/// each domain's order, and each tree drawn down its column. **Columns wrap into a new line past
/// `wrap` units**, as text does, so a long ledger fills the screen rather than a thin strip.
/// Parties sit in a column of their own on the left, and event nodes whose root the store does
/// not hold in a line of their own at the end.
pub fn layout(m: &Model, keep: &[bool], wrap: f64) -> Layout {
    let mut pos = vec![None; keep.len()];
    let mut height: f64 = TOP;
    let mut right: f64 = 0.0;
    // Parties.
    let parties: Vec<usize> = (0..keep.len()).filter(|&i| keep[i] && m.node(i).kind == NodeKind::Party).collect();
    for (row, &i) in parties.iter().enumerate() {
        let y = TOP + row as f64 * ROW_H;
        pos[i] = Some((0.0, y));
        height = height.max(y + NODE_H);
    }
    let left = if parties.is_empty() { 0.0 } else { NODE_W + DOMAIN_GAP };
    // Each root's visible tree members.
    let mut members: HashMap<usize, Vec<usize>> = HashMap::new();
    for (j, f) in m.facts.iter().enumerate() {
        if keep[j] && let Some(r) = f.root && r != j {
            members.entry(r).or_default().push(j);
        }
    }
    // Columns: (domain, offset, kind order) -> roots, in their order.
    let mut columns: BTreeMap<(String, i64, u8), Vec<usize>> = BTreeMap::new();
    for (i, &kept) in keep.iter().enumerate() {
        let rank = match m.node(i).kind {
            NodeKind::Topology => 0,
            NodeKind::Transaction => 1,
            NodeKind::Reassignment => 2,
            _ => continue,
        };
        if !kept && !members.contains_key(&i) {
            continue;
        }
        let f = &m.facts[i];
        columns.entry((f.domain.clone().unwrap_or_default(), f.offset.unwrap_or(-1), rank)).or_default().push(i);
    }
    let mut bands = Vec::new();
    let mut x = left;
    // The top of the current line, and the lowest point any column on it reached.
    let (mut line_top, mut line_bottom) = (TOP, TOP);
    let mut last_domain: Option<String> = None;
    // The column being filled: its next free row, its width, and whether it holds only topology
    // transactions. **Consecutive topology sequences share one column**, since none has a tree.
    let mut open: Option<(f64, f64, bool)> = None;
    for ((domain, _, rank), mut roots) in columns {
        let topology = rank == 0;
        let new_domain = last_domain.as_ref() != Some(&domain);
        let (mut y, mut width) = match open {
            Some((y, w, true)) if topology && !new_domain => (y, w),
            Some((_, w, _)) => {
                x += w + COL_GAP;
                (line_top, NODE_W)
            }
            None => (line_top, NODE_W),
        };
        if new_domain && last_domain.is_some() {
            x += DOMAIN_GAP - COL_GAP;
        }
        // Wrap, unless this column would open the line anyway.
        if x > left && x + NODE_W > wrap && y == line_top {
            x = left;
            line_top = line_bottom + LINE_GAP;
            y = line_top;
        }
        if new_domain {
            bands.push((format!("domain {domain}"), x, line_top - 24.0));
            last_domain = Some(domain);
        }
        roots.sort_by_key(|&r| m.node(r).int_prop("position").unwrap_or(0));
        for r in roots {
            if keep[r] {
                pos[r] = Some((x, y));
                y += ROW_H;
            }
            let mut tree = members.remove(&r).unwrap_or_default();
            tree.sort_by_key(|&j| m.facts[j].order);
            for j in tree {
                let indent = m.facts[j].depth.saturating_sub(1) as f64 * INDENT + if keep[r] { INDENT } else { 0.0 };
                pos[j] = Some((x + indent, y));
                width = width.max(indent + NODE_W);
                y += ROW_H;
            }
        }
        line_bottom = line_bottom.max(y);
        right = right.max(x + width);
        open = Some((y, width, topology));
    }
    height = height.max(line_bottom);
    // Event nodes whose root this store does not hold.
    let orphans: Vec<usize> = (0..keep.len()).filter(|&i| keep[i] && pos[i].is_none()).collect();
    if !orphans.is_empty() {
        let top = line_bottom + LINE_GAP;
        bands.push(("no root held".to_string(), left, top - 24.0));
        let per_row = (((wrap - left) / (NODE_W + COL_GAP)).floor() as usize).max(1);
        for (k, &i) in orphans.iter().enumerate() {
            let (cx, cy) = (left + (k % per_row) as f64 * (NODE_W + COL_GAP), top + (k / per_row) as f64 * ROW_H);
            pos[i] = Some((cx, cy));
            right = right.max(cx + NODE_W);
            height = height.max(cy + NODE_H);
        }
    }
    Layout { pos, bands, width: right.max(left + NODE_W), height: height + ROW_H }
}

#[cfg(test)]
mod tests {
    use super::*;
    use altcanton_explorer_api::Prop;

    struct G(Graph);

    impl G {
        fn new() -> G { G(Graph::default()) }
        fn node(mut self, id: &str, kind: NodeKind, props: &[(&str, Prop)]) -> G {
            self.0.nodes.push(Node {
                id: id.into(),
                kind,
                props: props.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
            });
            self
        }
        fn edge(mut self, from: &str, kind: &str, to: &str, index: Option<i64>) -> G {
            self.0.edges.push(Edge { from: from.into(), to: to.into(), kind: kind.into(), index });
            self
        }
    }

    fn s(v: &str) -> Prop { Prop::Str(v.into()) }
    fn i(v: i64) -> Prop { Prop::Int(v) }

    /// Tx 0 creates a Token for alice; tx 3 exercises Transfer on it, consuming it, and creates its
    /// successor for bob. Topology at 0 hosts alice on p1, at 1 hosts bob on p1, at 2 removes bob.
    fn ledger() -> Model {
        let tpl = |cid: &str| vec![("contract_id", s(cid)), ("template_module", s("token")),
            ("template_name", s("Token")), ("domain", s("d")), ("offset", i(0)), ("amount", i(5))];
        Model::new(G::new()
            .node("alice", NodeKind::Party, &[("party_id", s("alice::aa"))])
            .node("bob", NodeKind::Party, &[("party_id", s("bob::bb"))])
            .node("t0", NodeKind::Transaction, &[("domain", s("d")), ("offset", i(0))])
            .node("c0", NodeKind::Created, &tpl("c0").iter().map(|(k, v)| (*k, v.clone())).collect::<Vec<_>>())
            .node("t1", NodeKind::Transaction, &[("domain", s("d")), ("offset", i(3))])
            .node("x1", NodeKind::Exercised, &[("choice_name", s("Transfer")), ("offset", i(3))])
            .node("c1", NodeKind::Created, &tpl("c1").iter().map(|(k, v)| (*k, v.clone())).collect::<Vec<_>>())
            .node("h0", NodeKind::Topology, &[("domain", s("d")), ("offset", i(0)), ("position", i(0)),
                ("op", s("replace")), ("mapping", s("hosting")), ("party", s("alice::aa")), ("participant", s("p1"))])
            .node("h1", NodeKind::Topology, &[("domain", s("d")), ("offset", i(1)), ("position", i(0)),
                ("op", s("replace")), ("mapping", s("hosting")), ("party", s("bob::bb")), ("participant", s("p1"))])
            .node("h2", NodeKind::Topology, &[("domain", s("d")), ("offset", i(2)), ("position", i(0)),
                ("op", s("remove")), ("mapping", s("hosting")), ("party", s("bob::bb")), ("participant", s("p1"))])
            .edge("t0", "ACTION", "c0", Some(0))
            .edge("c0", "SIGNATORY", "alice", None)
            .edge("t1", "ACTION", "x1", Some(0))
            .edge("x1", "TARGET", "c0", None)
            .edge("x1", "CONSUMES", "c0", None)
            .edge("x1", "ACTED", "alice", None)
            .edge("x1", "CONSEQUENCE", "c1", Some(0))
            .edge("c1", "SIGNATORY", "bob", None)
            .edge("h0", "HOSTS", "alice", None)
            .edge("h1", "HOSTS", "bob", None)
            .edge("h2", "HOSTS", "bob", None)
            .0)
    }

    fn ix(m: &Model, id: &str) -> usize { m.by_id[id] }

    #[test]
    fn a_consumed_contract_reads_archived_and_its_successor_active() {
        let m = ledger();
        assert_eq!(m.facts[ix(&m, "c0")].status, Some(Status::Archived));
        assert_eq!(m.facts[ix(&m, "c1")].status, Some(Status::Active));
        assert_eq!(m.active_contracts(), vec![("c1".to_string(), "token:Token".to_string())]);
    }

    #[test]
    fn an_exercise_names_its_targets_template_and_sits_under_its_transaction() {
        let m = ledger();
        let x = &m.facts[ix(&m, "x1")];
        assert_eq!(x.template.as_deref(), Some("token:Token"));
        assert_eq!(x.root, Some(ix(&m, "t1")));
        assert_eq!((x.depth, x.order), (1, 1));
        let c = &m.facts[ix(&m, "c1")];
        assert_eq!((c.depth, c.order, c.root), (2, 2, Some(ix(&m, "t1"))));
        assert_eq!(c.domain.as_deref(), Some("d"));
    }

    #[test]
    fn a_removed_hosting_no_longer_counts() {
        let m = ledger();
        assert_eq!(m.hosted_by("p1"), BTreeSet::from(["alice::aa".to_string()]));
        assert!(m.hosted_by("p2").is_empty());
    }

    #[test]
    fn a_party_with_a_live_key_is_external() {
        let mut g = ledger().graph;
        let s = |v: &str| Prop::Str(v.into());
        g.nodes.push(Node { id: "k0".into(), kind: NodeKind::Topology, props: [
            ("domain", s("d")), ("offset", Prop::Int(4)), ("position", Prop::Int(0)), ("op", s("replace")),
            ("mapping", s("party_key")), ("party", s("alice::aa"))].into_iter().map(|(k, v)| (k.to_string(), v)).collect() });
        assert_eq!(Model::new(g.clone()).external(), BTreeSet::from(["alice::aa".to_string()]));
        g.nodes.push(Node { id: "k1".into(), kind: NodeKind::Topology, props: [
            ("domain", s("d")), ("offset", Prop::Int(5)), ("position", Prop::Int(0)), ("op", s("remove")),
            ("mapping", s("party_key")), ("party", s("alice::aa"))].into_iter().map(|(k, v)| (k.to_string(), v)).collect() });
        assert!(Model::new(g).external().is_empty());
    }

    #[test]
    fn a_party_filter_keeps_the_transaction_whose_tree_it_matches() {
        let m = ledger();
        let f = Filters { party: Some("bob::bb".into()), ..Filters::default() };
        let keep = visible(&m, &f);
        let shown: BTreeSet<&str> = (0..keep.len()).filter(|&i| keep[i]).map(|i| m.node(i).id.as_str()).collect();
        // c1's signatory is bob; t1 stays as its root; t0 and c0 hold nothing of bob's.
        assert_eq!(shown, BTreeSet::from(["t1", "c1", "h1", "h2"]));
    }

    #[test]
    fn an_active_filter_drops_archived_contracts_and_their_empty_roots() {
        let m = ledger();
        let f = Filters { status: StatusFilter::Active, ..Filters::default() };
        let keep = visible(&m, &f);
        let shown: BTreeSet<&str> = (0..keep.len()).filter(|&i| keep[i]).map(|i| m.node(i).id.as_str()).collect();
        assert_eq!(shown, BTreeSet::from(["t1", "c1"]));
    }

    #[test]
    fn hiding_a_kind_hides_it_and_parties_start_hidden() {
        let m = ledger();
        let keep = visible(&m, &Filters::default());
        assert!(!keep[ix(&m, "alice")]);
        let mut f = Filters::default();
        f.kinds.remove(&NodeKind::Topology);
        let keep = visible(&m, &f);
        assert!(!keep[ix(&m, "h0")] && keep[ix(&m, "t0")]);
    }

    #[test]
    fn search_matches_a_payload_value() {
        let m = ledger();
        let f = Filters { search: "c1".into(), ..Filters::default() };
        let keep = visible(&m, &f);
        assert!(keep[ix(&m, "c1")] && keep[ix(&m, "t1")] && !keep[ix(&m, "c0")]);
    }

    #[test]
    fn the_layout_puts_each_tree_down_its_column_in_order() {
        let m = ledger();
        let keep = visible(&m, &Filters::default());
        let l = layout(&m, &keep, 1e9);
        let p = |id: &str| l.pos[ix(&m, id)].unwrap();
        // Topology at offset 0 comes before tx 0 in the same domain, so its column is left.
        assert!(p("h0").0 < p("t0").0);
        // Topology at offsets 1 and 2 follows tx 0, and the two sequences share one column.
        assert!(p("t0").0 < p("h1").0 && p("h1").0 < p("t1").0);
        assert_eq!(p("h1").0, p("h2").0);
        assert!(p("h1").1 < p("h2").1);
        assert!(p("t0").0 < p("t1").0);
        // The tree goes down: root, exercise, its consequence, each indented further.
        assert!(p("t1").1 < p("x1").1 && p("x1").1 < p("c1").1);
        assert!(p("t1").0 < p("x1").0 && p("x1").0 < p("c1").0);
        assert!(l.pos[ix(&m, "alice")].is_none());
        assert_eq!(l.bands.len(), 1);
    }

    #[test]
    fn a_narrow_wrap_starts_a_new_line_below_the_deepest_column() {
        let m = ledger();
        let keep = visible(&m, &Filters::default());
        let wide = layout(&m, &keep, 1e9);
        let narrow = layout(&m, &keep, 2.0 * NODE_W);
        let p = |l: &Layout, id: &str| l.pos[ix(&m, id)].unwrap();
        // Unwrapped, every root sits on the first line.
        assert_eq!(p(&wide, "h0").1, p(&wide, "t1").1);
        // Wrapped, t1 starts a line of its own at the left, below everything before it.
        assert_eq!(p(&narrow, "t1").0, 0.0);
        let above = ["h0", "t0", "c0", "h1", "h2"].iter().map(|id| p(&narrow, id).1).fold(0.0, f64::max);
        assert!(p(&narrow, "t1").1 > above);
        assert!(narrow.width < wide.width && narrow.height > wide.height);
    }
}
