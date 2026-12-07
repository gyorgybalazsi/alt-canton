use crate::script::{self, fieldmap_canon, fieldmap_to_value, int, string, bytes, Script};
use crate::SurrealStore;
use altcanton_model::transaction::{Action, Transaction};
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
/// **`reassignment_counter` and `reassigned_to` joined with piece 2c.** A
/// reassignment writes both on the contract, and `domain` now names the domain
/// the contract sits on rather than the one it was created on. A payload field
/// of either name would overwrite the counter or put the contract in transit.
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
    pub async fn commit(&self, tx: &Transaction) -> Result<Committed, StoreError> {
        let mut s = Script::transaction();
        let dom = s.bind(string(altcanton_model::DomainId::LOCAL));

        // 1. Assign the next offset atomically. Two concurrent commits both write the
        //    counter, so the later one fails at commit on the write-write conflict.
        let off = s.let_var(
            "(UPSERT ONLY type::record('counter', ['offset']) \
             SET name = 'offset', value = (value ?? 0) + 1 RETURN VALUE value)");

        // Single preorder walk with parent + child-position context; every step below
        // (record writes, edge wiring) reads from this one vec, so node ordering can
        // never drift the way two independent traversals could.
        let nodes = tx.preorder_nodes();

        // 2. The Transaction record (carrying its seed) and its REQUESTED edges. The
        //    content-addressed contract_ids are already carried on each Create.
        let t = s.let_var(format!("type::record('transaction', [{dom}, {off}])"));
        let seed = s.bind(bytes(tx.seed.0.to_vec()));
        s.stmt(format!(
            "CREATE {t} CONTENT {{ domain: {dom}, offset: {off}, seed: {seed} }} RETURN NONE"));
        for p in &tx.submitters {
            let pv = s.party(&p.0);
            s.relate("requested", &pv, &t, &[]);
        }

        // 3. Each action record and its edges, in preorder. `vars[i]` names action i's
        //    record for the tree wiring below.
        let mut vars = Vec::with_capacity(nodes.len());
        let mut locked = Vec::new();
        for n in &nodes {
            vars.push(write_action(&mut s, &dom, &off, n.index, n.action, &mut locked)?);
        }
        // 4. ACTION (roots) and CONSEQUENCE (children) edges with `index`, driven by the
        //    same walk: a root (parent == None) gets an ACTION edge from the Transaction;
        //    every other node gets a CONSEQUENCE edge from its parent. `child_pos` is the
        //    edge `index`.
        for n in &nodes {
            let pos = int(n.child_pos as i64);
            match n.parent {
                None => s.relate("action", &t, &vars[n.index], &[("index", pos)]),
                Some(p) => s.relate("consequence", &vars[p], &vars[n.index], &[("index", pos)]),
            }
        }
        // 5. Drop `_lock` from every contract this commit write-locked.
        for c in &locked {
            s.stmt(format!("UPDATE {c} UNSET _lock RETURN NONE"));
        }
        let ret = s.stmt(format!("RETURN {off}"));

        let mut response = self.run(s).await?;
        let offset = match script::take(&mut response, ret)? {
            surrealdb::types::Value::Number(surrealdb::types::Number::Int(i)) => i,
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

/// Writes one action's record and its party edges, and returns the script variable
/// naming the record.
fn write_action(
    s: &mut Script,
    dom: &str,
    off: &str,
    idx: usize,
    action: &Action,
    locked: &mut Vec<String>,
) -> Result<String, StoreError> {
    let i = s.bind(int(idx as i64));
    match action {
        Action::Create(c) => {
            // Reserved-name guard: see `RESERVED_CREATED` for why the names stay refused.
            for k in c.arguments.0.keys() {
                if RESERVED_CREATED.contains(&k.as_str()) {
                    return Err(StoreError::Backend(format!("payload field '{k}' collides with a reserved Created property")));
                }
            }
            let cid = s.bind(string(c.contract_id.0.clone()));
            let package = s.bind(string(c.package.to_hex()));
            let module = s.bind(string(c.code_ref.module.clone()));
            let name = s.bind(string(c.code_ref.name.clone()));
            // The bytes first: `fieldmap_canon` validates, and the projection should never
            // walk a value `validate` refuses, such as an optional nested past its depth limit.
            let canon = s.bind(fieldmap_canon(&c.arguments)?);
            let args = s.bind(fieldmap_to_value(&c.arguments)?);
            let [salt, micros, at] = script::creation_values(&c.salt, c.created_at)?.map(|v| s.bind(v));
            let n = s.let_var(format!("type::record('created', {cid})"));
            // A second `CREATE` of a contract id fails: the id is the record's key.
            s.stmt(format!(
                "CREATE {n} CONTENT {{ contract_id: {cid}, package: {package}, template_module: {module}, \
                 template_name: {name}, domain: {dom}, offset: {off}, create_arguments: {args}, \
                 create_arguments_canon: {canon}, salt: {salt}, created_at_micros: {micros}, \
                 created_at: {at} }} RETURN NONE"));
            wire_parties(s, &n, "signatory", &c.signatories);
            wire_parties(s, &n, "observer", &c.observers);
            Ok(n)
        }
        Action::Exercise(ex) => {
            let choice = s.bind(string(ex.choice.clone()));
            let canon = s.bind(fieldmap_canon(&ex.argument)?);
            let arg = s.bind(fieldmap_to_value(&ex.argument)?);
            let n = s.let_var(format!("type::record('exercised', [{dom}, {off}, {i}])"));
            s.stmt(format!(
                "CREATE {n} CONTENT {{ choice_name: {choice}, domain: {dom}, offset: {off}, \
                 choice_argument: {arg}, choice_argument_canon: {canon} }} RETURN NONE"));
            let c = link_target(s, &n, off, &ex.target.0);
            if ex.consuming {
                link_consumes(s, &n, &c, &ex.target.0);
            }
            locked.push(c);
            wire_parties(s, &n, "acted", &ex.actors);
            wire_parties(s, &n, "choice_observer", &ex.choice_observers);
            Ok(n)
        }
        Action::Fetch(f) => {
            let n = s.let_var(format!("type::record('fetched', [{dom}, {off}, {i}])"));
            s.stmt(format!("CREATE {n} CONTENT {{ domain: {dom}, offset: {off} }} RETURN NONE"));
            let c = link_target(s, &n, off, &f.target.0);
            locked.push(c);
            wire_parties(s, &n, "acted", &f.actors);
            Ok(n)
        }
    }
}

/// Commit-time active re-check (§7.1/§9): the consistency snapshot was read before this
/// transaction opened, so a concurrent commit could have archived the target in the
/// window between. The `UPDATE` writes the target, so two commits that touch one
/// contract conflict, and the later one fails at commit rather than both landing. Then
/// the TARGET edge is written only if the contract exists and has no incoming CONSUMES,
/// or the whole commit is thrown back. For a *consuming* exercise this runs before
/// `link_consumes` on the same target, when no CONSUMES edge exists yet. A target created
/// earlier in this same transaction is active, so create-then-use still commits.
///
/// Returns the script variable naming the target.
fn link_target(s: &mut Script, n: &str, off: &str, cid: &str) -> String {
    let id = s.bind(string(cid));
    let c = s.let_var(format!("type::record('created', {id})"));
    s.throw_if(format!("!record::exists({c}) OR array::len({c}<-consumes) > 0"),
        format!("target contract {cid} is absent or archived"));
    s.stmt(format!("UPDATE {c} SET _lock = {off} RETURN NONE"));
    s.relate("target", n, &c, &[]);
    c
}

/// Single-archival guard (§9): the CONSUMES edge is written only if the contract exists
/// and is not already consumed, and the write itself fails on `consumes`' unique index if
/// a concurrent commit got there first. Either way the whole commit rolls back.
fn link_consumes(s: &mut Script, n: &str, c: &str, cid: &str) {
    s.throw_if(format!("!record::exists({c})"), format!("contract {cid} does not exist"));
    s.throw_if(format!("array::len({c}<-consumes) > 0"), format!("contract {cid} already consumed"));
    s.relate_once("consumes", n, c);
}

fn wire_parties(s: &mut Script, n: &str, rel: &str, parties: &[PartyId]) {
    for p in parties {
        let pv = s.party(&p.0);
        s.relate(rel, n, &pv, &[]);
    }
}
