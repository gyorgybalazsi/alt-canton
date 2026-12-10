use crate::script::{self, bytes, fieldmap_canon, fieldmap_to_value, int, object, record, string, Bulk, Script};
use surrealdb::types::{Array, RecordId, Value};
use crate::SurrealStore;
use altcanton_model::transaction::{Action, InterfaceRef, Transaction};
use altcanton_model::{ContractId, Offset, PartyId};
use altcanton_validation::StoreError;

pub use crate::script::timestamp_is_storable;

/// Names no payload field may take: the structural properties a `Created` node
/// carried under Neo4j, where the payload's leaves were properties beside them.
///
/// **SurrealDB keeps the payload apart**, as one `create_arguments` object, so none of
/// these can collide with a structural field any more. The list stays as the
/// protocol's reserved set, unchanged by the store migration: relaxing it changes
/// which transactions every node accepts, so it is a decision of its own, not a
/// side effect of a store port. The paragraphs below give each name's history, in
/// the present tense it was written in under Neo4j.
///
/// This is the only such list. `altcanton-view` rejects these names in a peer's
/// transaction, and `altcanton-execution`'s payload boundary rejects them before a
/// transaction exists.
///
/// **The host rejects these names in every payload, not only a create.** A
/// choice argument is its own `choice_argument` object, so it cannot collide. That
/// layout is one writer's detail rather than a guarantee, and an author should
/// not have to know which payload makes a name legal.
///
/// **Two names come from one writer each, and both belong here.** This module
/// sets `_lock` on the target of an exercise or a fetch and removes it at the
/// end of the commit, so a payload field of that name is overwritten and then
/// deleted. `altcanton-view` strips `tmp_tx` from every node in the transaction,
/// `Created` included, so a payload field of that name vanishes in silence.
/// Both losses leave the stored payload disagreeing with the contract id it was
/// hashed from.
///
/// **`domain` joined the list with piece 2a.** Every `Created` node carries the
/// domain its creating transaction was ordered on, and a recipient's domain
/// check reads it. A payload field of that name would overwrite it, and the
/// contract would then read as created on whatever domain the payload named.
///
/// **`reassignment_counter` and `reassigned_to` joined with piece 2c**, when a
/// reassignment wrote both on the contract. Since issue #401 none writes them: a
/// `created` record never changes, and `reads::latest_move` reads a contract's moves
/// off its `reassignment` records. The names stay reserved, so a store written
/// before #401, which still holds them, never meets a payload field of either name.
///
/// **`package` joined with code identity.** It holds the hex package id the
/// contract was created under, and a payload field of that name would replace it.
///
/// **`choice_name` is deliberately absent**, though `altcanton-view` once listed
/// it. It belongs to an `exercised` record, whose payload is its own `choice_argument`
/// object. No writer sets or removes it on a `created` record.
pub const RESERVED_CREATED: &[&str] = &[
    "contract_id", "template_module", "template_name", "offset", "domain", "tmp_offset",
    "tmp_idx", "tmp_tx", "_lock", "reassignment_counter", "reassigned_to", "package",
    // #260, R4: the participant offset, the first domain and the witnesses.
    "ledger_offset", "first_domain", "witnesses", "node_id",
];

#[derive(Debug)]
pub struct Committed {
    pub offset: Offset,
    pub contract_ids: Vec<ContractId>,
}

impl SurrealStore {
    /// Commit `tx` as Layer 1's single shared ledger: one transaction that assigns the
    /// next offset, writes every action and its edges, and re-checks every target.
    ///
    /// **The whole write is one script**, so it commits or rolls back whole: the server
    /// discards everything on the first failing statement, a `THROW` included. Neo4j's
    /// explicit rollback-on-error has no counterpart to forget.
    ///
    /// **Each table is written in one statement** (issue #292), as the participant's apply
    /// writes it. The rows name their records, and an exercise's or a fetch's record is
    /// keyed by the offset, so the offset is read first and the script claims exactly that
    /// one: a commit that landed in between moved the counter, and this one is thrown back,
    /// as two concurrent commits were before, where the later failed on the counter's
    /// write-write conflict.
    pub async fn commit(&self, tx: &Transaction) -> Result<Committed, StoreError> {
        let mut read = Script::new();
        let i = read.stmt("RETURN type::record('counter', ['offset']).value ?? 0");
        let mut response = self.run(read).await?;
        let offset = match script::take(&mut response, i)? {
            surrealdb::types::Value::Number(surrealdb::types::Number::Int(i)) => i + 1,
            other => return Err(StoreError::Backend(format!("the offset counter holds {other:?}"))),
        };

        let mut s = Script::transaction();
        let dom = s.bind(string(altcanton_model::DomainId::LOCAL));
        // 1. Claim the offset atomically. Two concurrent commits both write the counter, so
        //    the later one fails at commit on the write-write conflict, and one that read
        //    the counter before another commit landed is thrown back here.
        let off = s.let_var(
            "(UPSERT ONLY type::record('counter', ['offset']) \
             SET name = 'offset', value = (value ?? 0) + 1 RETURN VALUE value)");
        let expected = s.bind(int(offset));
        s.throw_if(format!("{off} != {expected}"), "the offset moved while this commit was built");

        // Single preorder walk with parent + child-position context; every step below
        // (record writes, edge wiring) reads from this one vec, so node ordering can
        // never drift the way two independent traversals could.
        let nodes = tx.preorder_nodes();

        // 2. The Transaction record (carrying its seed) and its REQUESTED edges. The
        //    content-addressed contract_ids are already carried on each Create.
        let dv = string(altcanton_model::DomainId::LOCAL);
        let t = record("transaction", Array::from(vec![dv.clone(), int(offset)]));
        let seed = s.bind(bytes(tx.seed.0.to_vec()));
        let tv = s.bind(Value::RecordId(t.clone()));
        s.stmt(format!(
            "CREATE {tv} CONTENT {{ domain: {dom}, offset: {off}, seed: {seed} }} RETURN NONE"));
        let mut bulk = Bulk::new();
        for p in &tx.submitters {
            let pv = bulk.party(&p.0);
            bulk.edge("requested", &pv, &t, []);
        }

        // 3. Each action's row and its edges, in preorder. `ids[i]` names action i's
        //    record for the tree wiring below.
        let mut ids = Vec::with_capacity(nodes.len());
        let mut targets = Targets { creates: nodes.iter().filter_map(|n| match n.action {
            Action::Create(c) => Some(c.contract_id.0.clone()),
            _ => None,
        }).collect(), ..Targets::default() };
        for n in &nodes {
            ids.push(write_action(&mut bulk, &mut targets, &dv, offset, n.index, n.action)?);
        }
        // 4. ACTION (roots) and CONSEQUENCE (children) edges with `index`, driven by the
        //    same walk: a root (parent == None) gets an ACTION edge from the Transaction;
        //    every other node gets a CONSEQUENCE edge from its parent. `child_pos` is the
        //    edge `index`.
        for n in &nodes {
            let pos = int(n.child_pos as i64);
            match n.parent {
                None => bulk.edge("action", &t, &ids[n.index], [("index", pos)]),
                Some(p) => bulk.edge("consequence", &ids[p], &ids[n.index], [("index", pos)]),
            }
        }
        // 5. The records, then the commit-time re-check of every target against them, then
        //    the edges, then `_lock` dropped from every contract this commit write-locked.
        bulk.write_records(&mut s, &[]);
        targets.check_and_lock(&mut s, &off);
        bulk.write_edges(&mut s);
        targets.unlock(&mut s);
        let ret = s.stmt(format!("RETURN {off}"));

        let mut response = self.run(s).await?;
        match script::take(&mut response, ret)? {
            surrealdb::types::Value::Number(surrealdb::types::Number::Int(i)) if i == offset => {}
            other => return Err(StoreError::Backend(format!("the offset counter returned {other:?}"))),
        };
        // Preorder Create ids, in preorder (deterministic by construction).
        let contract_ids: Vec<ContractId> = nodes.iter().filter_map(|n| match n.action {
            Action::Create(c) => Some(c.contract_id.clone()),
            _ => None,
        }).collect();
        Ok(Committed { offset: Offset(offset), contract_ids })
    }
}

/// The contracts a commit's exercises and fetches target, for the commit-time re-check
/// (§7.1/§9): the consistency snapshot was read before this transaction opened, so a
/// concurrent commit could have archived a target in the window between.
#[derive(Default)]
struct Targets {
    /// Every target, once, in the order first seen, and the same set for lookup.
    all: Vec<RecordId>,
    seen: std::collections::HashSet<String>,
    /// Every contract this transaction creates, and those an earlier action created.
    creates: std::collections::HashSet<String>,
    created: std::collections::HashSet<String>,
    /// Contracts an earlier action of this transaction consumed.
    consumed: std::collections::HashSet<String>,
    /// The first target, in preorder, that an earlier action consumed or that a later
    /// action creates.
    out_of_order: Option<String>,
}

impl Targets {
    /// Records that a create of this transaction has been written, in preorder.
    fn create(&mut self, cid: &str) {
        self.created.insert(cid.to_string());
    }

    /// Records that an action targets `cid`, and consumes it if `consuming`. The per-row
    /// write checked each target when its action was written, so a contract consumed by
    /// an earlier action of the same transaction read as archived to every later one, and
    /// one a later action creates read as absent. The bulk check below reads the store
    /// after every record of this transaction and before any of its `consumes` edges, so
    /// both cases are caught here, in preorder, instead.
    fn add(&mut self, cid: &str, consuming: bool) -> RecordId {
        let c = record("created", cid);
        let early = self.creates.contains(cid) && !self.created.contains(cid);
        if self.consumed.contains(cid) || early {
            self.out_of_order.get_or_insert_with(|| cid.to_string());
        }
        if self.seen.insert(cid.to_string()) {
            self.all.push(c.clone());
        }
        if consuming {
            self.consumed.insert(cid.to_string());
        }
        c
    }

    /// Throws the commit back if any target is absent or archived, then writes `_lock` on
    /// every one. The `UPDATE` writes the targets, so two commits that touch one contract
    /// conflict, and the later one fails at commit rather than both landing. It runs after
    /// the records, so a target created earlier in this same transaction is active, and
    /// create-then-use still commits.
    fn check_and_lock(&self, s: &mut Script, off: &str) {
        if let Some(cid) = &self.out_of_order {
            let m = s.bind(string(format!("target contract {cid} is absent or archived")));
            s.stmt(format!("THROW {m}"));
        }
        if self.all.is_empty() { return; }
        let all = s.bind(Value::Array(self.all.iter().cloned().map(Value::RecordId).collect::<Vec<_>>().into()));
        let bad = s.let_var(format!(
            "array::filter({all}, |$c| !record::exists($c) OR array::len($c<-consumes) > 0)"));
        s.stmt(format!(
            "IF array::len({bad}) > 0 {{ THROW string::concat('target contract ', \
             <string> record::id({bad}[0]), ' is absent or archived') }}"));
        s.stmt(format!("UPDATE {all} SET _lock = {off} RETURN NONE"));
    }

    fn unlock(&self, s: &mut Script) {
        if self.all.is_empty() { return; }
        let all = s.bind(Value::Array(self.all.iter().cloned().map(Value::RecordId).collect::<Vec<_>>().into()));
        s.stmt(format!("UPDATE {all} UNSET _lock RETURN NONE"));
    }
}

/// An action's interface as three projection fields (#264, I6), in alt-canton's flat shapes
/// beside `template_name`: `interface_module`, `interface_name` and `interface_package`.
/// `None` writes none of them, since `object` leaves a `NONE` field out. Nothing reads them
/// back: the projection serves queries and the explorer. `altcanton-view` writes the same three.
pub fn interface_fields(i: &Option<InterfaceRef>) -> [(&'static str, Value); 3] {
    match i {
        None => [("interface_module", Value::None), ("interface_name", Value::None),
            ("interface_package", Value::None)],
        Some(i) => [("interface_module", string(i.code_ref.module.clone())),
            ("interface_name", string(i.code_ref.name.clone())),
            ("interface_package", string(i.package.to_hex()))],
    }
}

/// Adds one action's row and its edges to `bulk`, and returns the action's record.
fn write_action(
    bulk: &mut Bulk,
    targets: &mut Targets,
    dom: &Value,
    offset: i64,
    idx: usize,
    action: &Action,
) -> Result<RecordId, StoreError> {
    let event = |table: &str| record(table, Array::from(vec![dom.clone(), int(offset), int(idx as i64)]));
    match action {
        Action::Create(c) => {
            // Reserved-name guard: see `RESERVED_CREATED` for why the names stay refused.
            for k in c.arguments.0.keys() {
                if RESERVED_CREATED.contains(&k.as_str()) {
                    return Err(StoreError::Backend(format!("payload field '{k}' collides with a reserved Created property")));
                }
            }
            // The bytes first: `fieldmap_canon` validates, and the projection should never
            // walk a value `validate` refuses, such as an optional nested past its depth limit.
            let canon = fieldmap_canon(&c.arguments)?;
            let args = fieldmap_to_value(&c.arguments)?;
            let [salt, micros, at] = script::creation_values(&c.salt, c.created_at)?;
            let n = record("created", c.contract_id.0.as_str());
            targets.create(&c.contract_id.0);
            // A second write of a contract id fails: the id is the record's key, and the
            // insert carries no `IGNORE`.
            bulk.record("created", object([
                ("id", Value::RecordId(n.clone())), ("contract_id", string(c.contract_id.0.clone())),
                ("package", string(c.package.to_hex())), ("template_module", string(c.code_ref.module.clone())),
                ("template_name", string(c.code_ref.name.clone())), ("domain", dom.clone()),
                ("offset", int(offset)), ("create_arguments", args), ("create_arguments_canon", canon),
                ("salt", salt), ("created_at_micros", micros), ("created_at", at),
            ]));
            wire_parties(bulk, &n, "signatory", &c.signatories);
            wire_parties(bulk, &n, "observer", &c.observers);
            Ok(n)
        }
        Action::Exercise(ex) => {
            let canon = fieldmap_canon(&ex.argument)?;
            let arg = fieldmap_to_value(&ex.argument)?;
            let n = event("exercised");
            bulk.record("exercised", object([
                ("id", Value::RecordId(n.clone())), ("choice_name", string(ex.choice.clone())),
                ("domain", dom.clone()), ("offset", int(offset)),
                ("choice_argument", arg), ("choice_argument_canon", canon),
            ].into_iter().chain(interface_fields(&ex.interface))));
            let c = targets.add(&ex.target.0, ex.consuming);
            bulk.edge("target", &n, &c, []);
            // Single-archival guard (§9): the target check above refuses a consumed contract,
            // and `consumes`' unique index refuses a second edge, in this write or a
            // concurrent one. Either way the whole commit rolls back.
            if ex.consuming {
                bulk.edge_once("consumes", &n, &c);
            }
            wire_parties(bulk, &n, "acted", &ex.actors);
            wire_parties(bulk, &n, "choice_observer", &ex.choice_observers);
            Ok(n)
        }
        Action::Fetch(f) => {
            let n = event("fetched");
            bulk.record("fetched", object([
                ("id", Value::RecordId(n.clone())), ("domain", dom.clone()), ("offset", int(offset)),
            ].into_iter().chain(interface_fields(&f.interface))));
            let c = targets.add(&f.target.0, false);
            bulk.edge("target", &n, &c, []);
            wire_parties(bulk, &n, "acted", &f.actors);
            Ok(n)
        }
    }
}

fn wire_parties(bulk: &mut Bulk, n: &RecordId, rel: &'static str, parties: &[PartyId]) {
    for p in parties {
        let pv = bulk.party(&p.0);
        bulk.edge(rel, n, &pv, []);
    }
}
