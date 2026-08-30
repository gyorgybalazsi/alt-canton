//! §6.1's decomposition: one view per action, merged by informee role.
//!
//! A child folds into its parent's core when their role maps match exactly.
//! Two actions can share an informee set while differing in who confirms, and
//! folding those together would give one core two answers about its confirmers.

use crate::projection::{action_confirmers, action_informees, index_local_stakeholders, LocalIndex};
use crate::store::StoreError;
use crate::view::{Anchor, ContractIndex, CoreAction, CoreExercise, CoreKind, Informee,
    InputContract, Role, Subview, View};
use altcanton_model::transaction::{Action, PreorderNode, Transaction};
use altcanton_model::{derive_node_seed, ContractId, PartyId, Seed};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug)]
pub enum DecomposeError {
    /// A target the index does not hold. A view carries its core's input
    /// contracts (§6.3 item 3), so a decomposition cannot fill one without the
    /// contract's content, and it must not guess an empty informee set.
    MissingInput(ContractId),
    /// A store lookup failed. `decompose`'s only store today is `&ContractIndex`
    /// (see `roles_of`'s two `map_err(DecomposeError::Store)` calls), and its
    /// `contract_info` always returns `Ok` — so nothing reaches this variant
    /// yet. It exists because `action_informees`/`action_confirmers` are typed
    /// against `LedgerStore` and so can fail for a real store, and `map_err`
    /// needs somewhere to put that failure. A signature change — `decompose`
    /// accepting a real store instead of `&ContractIndex` — is what would
    /// reach it, not merely a different caller.
    Store(StoreError),
}

impl std::fmt::Display for DecomposeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DecomposeError::MissingInput(id) => write!(f, "no input contract for {}", id.0),
            DecomposeError::Store(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for DecomposeError {}

/// One action's informees, each with its role. `BTreeMap` so two actions'
/// maps compare as maps rather than as orders: the fold predicate is equality.
type Roles = BTreeMap<PartyId, Role>;

/// Everything the recursive construction reads, gathered once. Passing these
/// six as arguments would trip `clippy::too_many_arguments`.
struct Walk<'a> {
    nodes: &'a [PreorderNode<'a>],
    /// `kids[i]` holds node `i`'s children, in consequence order.
    kids: Vec<Vec<usize>>,
    roles: Vec<Roles>,
    seeds: Vec<Seed>,
    /// `creates_below[i]` holds every contract id created in node `i`'s subtree,
    /// including by node `i` itself.
    creates_below: Vec<BTreeSet<ContractId>>,
    /// Every contract this transaction creates, as an input contract. A view
    /// whose core targets a contract another *root* created needs it, and the
    /// index does not hold it: the store has never heard of it.
    created: BTreeMap<ContractId, InputContract>,
    index: &'a ContractIndex,
}

/// One view per root action (§6.1). Each holds its topmost action, every
/// descendant whose informee roles match exactly, that core's input contracts,
/// and the views of the descendants that did not match.
pub fn decompose(tx: &Transaction, index: &ContractIndex) -> Result<Vec<View>, DecomposeError> {
    let nodes = tx.preorder_nodes();
    let locals = index_local_stakeholders(tx);
    require_inputs(&nodes, &locals, index)?;

    let mut kids: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    let mut roles: Vec<Roles> = Vec::with_capacity(nodes.len());
    let mut seeds: Vec<Seed> = vec![Seed::ZERO; nodes.len()];
    // `preorder_nodes` yields node `i` at position `i`, and a parent before every
    // child. So a child reads its parent's seed from a slot already written, and
    // `roles[i]` lines up with `nodes[i]` by push order.
    for n in &nodes {
        if let Some(parent) = n.parent { kids[parent].push(n.index); }
        seeds[n.index] = match n.parent {
            None => derive_node_seed(&tx.seed, n.child_pos as u32),
            Some(parent) => derive_node_seed(&seeds[parent], n.child_pos as u32),
        };
        roles.push(roles_of(n.action, index, &locals)?);
    }

    let mut creates_below: Vec<BTreeSet<ContractId>> = vec![BTreeSet::new(); nodes.len()];
    // Reverse preorder: every child's index is above its parent's, so a
    // parent's set unions sets already complete.
    for n in nodes.iter().rev() {
        let mut below = BTreeSet::new();
        if let Action::Create(c) = n.action { below.insert(c.contract_id.clone()); }
        for &k in &kids[n.index] { below.extend(creates_below[k].iter().cloned()); }
        creates_below[n.index] = below;
    }

    let created: BTreeMap<ContractId, InputContract> = nodes.iter()
        .filter_map(|n| match n.action {
            Action::Create(c) => Some((c.contract_id.clone(), InputContract {
                contract_id: c.contract_id.clone(), code_ref: c.code_ref.clone(),
                signatories: c.signatories.to_vec(), observers: c.observers.clone(),
                arguments: c.arguments.clone(),
            })),
            _ => None,
        }).collect();

    let walk = Walk { nodes: &nodes, kids, roles, seeds, creates_below, created, index };
    Ok(nodes.iter().filter(|n| n.parent.is_none()).map(|n| build_view(n.index, &walk)).collect())
}

/// Every target that is not created inside this transaction must be in the
/// index, because a view carries it and because the informee rules read its
/// signatories. `LedgerStore` answers a missing contract with an empty
/// `ContractInfo`, which would produce a wrong informee set in silence.
fn require_inputs(nodes: &[PreorderNode<'_>], locals: &LocalIndex, index: &ContractIndex)
    -> Result<(), DecomposeError>
{
    for n in nodes {
        let target = match n.action {
            Action::Exercise(ex) => &ex.target,
            Action::Fetch(f) => &f.target,
            Action::Create(_) => continue,
        };
        if locals.contains_key(&target.0) { continue; }
        if index.get(target).is_none() {
            return Err(DecomposeError::MissingInput(target.clone()));
        }
    }
    Ok(())
}

fn roles_of(action: &Action, index: &ContractIndex, locals: &LocalIndex)
    -> Result<Roles, DecomposeError>
{
    let informees = action_informees(action, index, locals).map_err(DecomposeError::Store)?;
    let confirmers = action_confirmers(action, index, locals).map_err(DecomposeError::Store)?;
    let mut roles: Roles = informees.into_iter().map(|p| (p, Role::Plain)).collect();
    // Every confirmer is an informee by construction, for all three kinds. The
    // insert covers it either way rather than asserting a fact this function
    // does not own.
    for p in confirmers { roles.insert(p, Role::Confirming); }
    Ok(roles)
}

fn build_view(top: usize, w: &Walk<'_>) -> View {
    // The core: `top`, and every descendant reachable through nodes whose roles
    // equal `top`'s. "Matches its parent" and "matches the top" are the same
    // predicate here, which is what makes §6.1's fold transitive.
    let mut core_nodes = vec![top];
    let mut queue = vec![top];
    while let Some(at) = queue.pop() {
        for &k in &w.kids[at] {
            if w.roles[k] != w.roles[top] { continue; }
            core_nodes.push(k);
            queue.push(k);
        }
    }
    // Preorder over the core, so the topmost is index 0 and a parent precedes
    // its children. §6.6 will hash this list, and a stable order is what makes
    // two decompositions of one transaction agree. The walk above is
    // last-in-first-out, so the sort is what supplies the order rather than
    // tidying one.
    core_nodes.sort_unstable();
    let core_of: BTreeMap<usize, usize> =
        core_nodes.iter().enumerate().map(|(i, &n)| (n, i)).collect();

    let core: Vec<CoreAction> = core_nodes.iter().map(|&n| {
        let node = &w.nodes[n];
        CoreAction {
            node_seed: w.seeds[n],
            parent: if n == top { None } else {
                let parent = node.parent.expect("only the top of a core has no parent");
                Some(Anchor { core_index: core_of[&parent], position: node.child_pos as u32 })
            },
            kind: core_kind(node.action),
        }
    }).collect();

    let mut subviews: Vec<Subview> = Vec::new();
    for &n in &core_nodes {
        for &k in &w.kids[n] {
            if w.roles[k] == w.roles[top] { continue; }
            subviews.push(Subview {
                anchor: Anchor { core_index: core_of[&n], position: w.nodes[k].child_pos as u32 },
                view: build_view(k, w),
            });
        }
    }

    // The targets this core reaches and this subtree does not create. A
    // contract the re-interpretation of this subtree mints again is not an
    // input: `resolve` finds it in the in-transaction table.
    //
    // A target another *root* created is an input, and it comes from the
    // transaction rather than from the index, which has never heard of it. The
    // view carries it because its recipient may hold no view of that other
    // root, and §6.3 item 3 accepts the divulgence that follows.
    let minted_here = &w.creates_below[top];
    let mut inputs: BTreeMap<ContractId, InputContract> = BTreeMap::new();
    for &n in &core_nodes {
        let target = match w.nodes[n].action {
            Action::Exercise(ex) => &ex.target,
            Action::Fetch(f) => &f.target,
            Action::Create(_) => continue,
        };
        if minted_here.contains(target) { continue; }
        let content = w.created.get(target).or_else(|| w.index.get(target))
            .expect("require_inputs proved every target is created in-transaction or indexed");
        inputs.insert(target.clone(), content.clone());
    }

    let informees: Vec<Informee> = w.roles[top].iter()
        .map(|(party, &role)| Informee { party: party.clone(), role }).collect();
    let threshold = informees.iter().filter(|i| i.role == Role::Confirming).count();

    View { core, inputs: inputs.into_values().collect(), informees, threshold, subviews }
}

fn core_kind(action: &Action) -> CoreKind {
    match action {
        Action::Create(c) => CoreKind::Create(c.clone()),
        Action::Fetch(f) => CoreKind::Fetch(f.clone()),
        Action::Exercise(ex) => CoreKind::Exercise(CoreExercise {
            target: ex.target.clone(), choice: ex.choice.clone(), actors: ex.actors.clone(),
            choice_observers: ex.choice_observers.clone(), argument: ex.argument.clone(),
            consuming: ex.consuming,
        }),
    }
}
