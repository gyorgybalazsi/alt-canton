//! Large, valid transactions for the benchmarks.
//!
//! A generated transaction passes Layer 1's consistency and authorization
//! against the [`FakeStore`] it comes with, and every create's id derives from
//! its node seed, so §9's check 2 passes too. A benchmark of a path that
//! rejects early measures the rejection, so validity is what makes the numbers
//! mean anything.
//!
//! **The informee pattern.** Every exercise `n` targets an existing contract
//! signed by its parent's owner and its own owner, `o(parent)` and `o(n)`, with
//! one observer. Its actor is `o(parent)`, which the parent's context holds, so
//! Canton's one-level rule authorizes it. Below `n`, the leaves cycle through
//! three kinds:
//!
//! - a create signed by `o(parent)` and `o(n)`, observed by the same observer.
//!   Its role map equals `n`'s, so §6.1 folds it into `n`'s view;
//! - a create signed by `o(n)` alone and observed by another party, which
//!   forms a view of its own;
//! - a fetch of an existing contract signed by `o(n)`, also a view of its own.
//!
//! Owners and observers are drawn from `parties` by a fixed hash of the node's
//! path, so a run is reproducible and the parties spread evenly.

use crate::FakeStore;
use altcanton_model::fieldmap::{canonical_bytes, FieldMap, Value};
use altcanton_model::transaction::{Action, Create, Exercise, Fetch, Transaction};
use altcanton_model::{derive_contract_id, derive_node_seed, derive_salt, CodeRef, ContractId,
    NonEmpty, PackageId, PartyId, Salt, Seed};
use altcanton_validation::{ContractIndex, InputContract};
use std::collections::BTreeMap;

/// The shape of a generated transaction's tree.
#[derive(Clone, Copy, Debug)]
pub enum Shape {
    /// One root exercise with `nodes - 1` leaf consequences: a batch payout.
    Wide,
    /// Exercises `fanout` wide down to the depth that reaches `nodes`, leaves
    /// below the last level. A deep workflow with a lot of fan-out.
    Balanced { fanout: usize },
    /// A chain of exercises, each with `leaves` leaf consequences beside the
    /// next exercise. The longest path the tree can have for its size.
    Deep { leaves: usize },
}

/// A generated transaction and everything a benchmark needs around it.
pub struct Scenario {
    pub tx: Transaction,
    /// The existing contracts it targets, for Layer 1 and the projection.
    pub store: FakeStore,
    /// The same contracts, for `decompose`.
    pub index: ContractIndex,
    /// The same contracts, in creation order, for seeding a real store.
    pub inputs: Vec<InputContract>,
    /// Every party the generator drew from.
    pub parties: Vec<PartyId>,
    /// Node count, by preorder.
    pub nodes: usize,
}

struct Gen {
    parties: Vec<PartyId>,
    store: FakeStore,
    index: ContractIndex,
    inputs: Vec<InputContract>,
    nodes: usize,
    budget: usize,
}

fn mix(mut x: u64) -> u64 {
    // splitmix64's finaliser: a fixed, well-spread function of the path.
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// The ledger time every generated transaction runs at, and every input was
/// created at, in microseconds since the epoch.
pub const LEDGER_TIME: i64 = 1_780_000_000_000_000;

/// The build every generated contract runs. No component has these bytes: the
/// CPU stages compare package ids and never load one.
pub const PACKAGE: PackageId = PackageId([0xbe; 32]);

/// A payload of five scalars and one nested field, a list of two records, so
/// the hashing and the canonical encoding walk a nested value as a real
/// contract's would.
fn payload(owner: &PartyId, n: u64) -> FieldMap {
    let leg = |i: i64| {
        let mut r = BTreeMap::new();
        r.insert("account".to_string(), Value::Text(format!("acct-{}", (n as i64 + i) % 1_000)));
        r.insert("quantity".to_string(), Value::Int64((n as i64 % 97) + i));
        Value::Record(r)
    };
    let mut m = BTreeMap::new();
    m.insert("owner".to_string(), Value::Party(owner.0.clone()));
    m.insert("amount".to_string(), Value::Int64((n % 10_000) as i64));
    m.insert("currency".to_string(), Value::Text("USD".to_string()));
    m.insert("settled".to_string(), Value::Bool(n.is_multiple_of(2)));
    m.insert("due".to_string(), Value::Timestamp(LEDGER_TIME + (n % 1_000_000_000) as i64));
    m.insert("legs".to_string(), Value::List(vec![leg(0), leg(1)]));
    FieldMap(m)
}

impl Gen {
    fn party(&self, key: u64) -> PartyId {
        self.parties[(mix(key) % self.parties.len() as u64) as usize].clone()
    }

    /// An existing contract, registered in the fake store, the index and the
    /// input list. Its id is content-addressed like a real one, so it has a
    /// real id's length.
    fn existing(&mut self, sigs: Vec<PartyId>, obs: Vec<PartyId>, key: u64) -> ContractId {
        let code_ref = CodeRef::new("bench", "Holding");
        let arguments = payload(&sigs[0], key);
        let mut salt = [0u8; 32];
        salt[..8].copy_from_slice(&key.to_be_bytes());
        salt[8] = 0xee;
        let salt = Salt(salt);
        let created_at = LEDGER_TIME - 1_000_000;
        let id = derive_contract_id(&salt, created_at, &PACKAGE, &code_ref, &canonical_bytes(&arguments),
            &sigs, &obs);
        let s: Vec<&str> = sigs.iter().map(|p| p.0.as_str()).collect();
        let o: Vec<&str> = obs.iter().map(|p| p.0.as_str()).collect();
        self.store.insert_active(&id.0, &s, &o);
        let c = InputContract { contract_id: id.clone(), salt, created_at, package: PACKAGE, code_ref,
            signatories: sigs, observers: obs, arguments };
        debug_assert_eq!(c.derived_id(), id);
        self.index.insert(c.clone());
        self.inputs.push(c);
        id
    }

    fn create(&mut self, seed: &Seed, sigs: Vec<PartyId>, obs: Vec<PartyId>, key: u64) -> Action {
        self.nodes += 1;
        let code_ref = CodeRef::new("bench", "Iou");
        let arguments = payload(&sigs[0], key);
        let salt = derive_salt(seed);
        let contract_id = derive_contract_id(&salt, LEDGER_TIME, &PACKAGE, &code_ref,
            &canonical_bytes(&arguments), &sigs, &obs);
        Action::Create(Create { contract_id, salt, created_at: LEDGER_TIME, package: PACKAGE, code_ref,
            signatories: NonEmpty::new(sigs).expect("a create has a signatory"), observers: obs, arguments })
    }

    /// Leaf `i` under the exercise owned by `owner`, whose parent's owner is
    /// `up` and whose observer is `watcher`.
    fn leaf(&mut self, seed: &Seed, i: usize, key: u64, up: &PartyId, owner: &PartyId, watcher: &PartyId)
        -> Action
    {
        match i % 3 {
            0 => self.create(seed, vec![up.clone(), owner.clone()], vec![watcher.clone()], key),
            1 => {
                let other = self.party(key ^ 0x0b5e);
                self.create(seed, vec![owner.clone()], vec![other], key)
            }
            _ => {
                self.nodes += 1;
                let target = self.existing(vec![owner.clone()], vec![], key ^ 0xfe7c);
                Action::Fetch(Fetch { target, actors: NonEmpty::one(owner.clone()), interface: None })
            }
        }
    }

    /// An exercise acted by `up`, on a contract `up` and a fresh owner sign.
    /// `kids` says what hangs below it.
    fn exercise(&mut self, seed: &Seed, key: u64, up: &PartyId, kids: Kids) -> Action {
        self.nodes += 1;
        let owner = self.party(key);
        let watcher = self.party(key ^ 0x0b5);
        let target = self.existing(vec![up.clone(), owner.clone()], vec![watcher.clone()], key);
        let mut consequences = Vec::new();
        match kids {
            Kids::Leaves(n) => {
                for i in 0..n {
                    if self.budget == 0 { break; }
                    self.budget -= 1;
                    let s = derive_node_seed(seed, i as u32);
                    let k = mix(key ^ ((i as u64 + 1) << 20));
                    consequences.push(self.leaf(&s, i, k, up, &owner, &watcher));
                }
            }
            Kids::Tree { fanout, depth } => {
                for i in 0..fanout {
                    if self.budget == 0 { break; }
                    self.budget -= 1;
                    let s = derive_node_seed(seed, i as u32);
                    let k = mix(key ^ ((i as u64 + 1) << 20));
                    let a = if depth == 0 {
                        self.leaf(&s, i, k, up, &owner, &watcher)
                    } else {
                        self.exercise(&s, k, &owner, Kids::Tree { fanout, depth: depth - 1 })
                    };
                    consequences.push(a);
                }
            }
            Kids::Chain { leaves, length } => {
                let mut pos = 0u32;
                for i in 0..leaves {
                    if self.budget == 0 { break; }
                    self.budget -= 1;
                    let s = derive_node_seed(seed, pos);
                    pos += 1;
                    let k = mix(key ^ ((i as u64 + 1) << 20));
                    consequences.push(self.leaf(&s, i, k, up, &owner, &watcher));
                }
                if length > 0 && self.budget > 0 {
                    self.budget -= 1;
                    let s = derive_node_seed(seed, pos);
                    let k = mix(key ^ 0xc4a1);
                    consequences.push(self.exercise(&s, k, &owner, Kids::Chain { leaves, length: length - 1 }));
                }
            }
        }
        Action::Exercise(Exercise { target, choice: "Settle".to_string(),
            actors: NonEmpty::one(up.clone()), choice_observers: vec![],
            argument: payload(up, key ^ 0xa5), consuming: true, consequences, interface: None })
    }
}

#[derive(Clone, Copy)]
enum Kids {
    Leaves(usize),
    Tree { fanout: usize, depth: usize },
    Chain { leaves: usize, length: usize },
}

/// A valid transaction of about `nodes` actions in `shape`, over `parties`
/// parties, submitted by the first. Deterministic in its arguments.
pub fn scenario(shape: Shape, nodes: usize, parties: usize) -> Scenario {
    assert!(nodes >= 2 && parties >= 2);
    let parties: Vec<PartyId> = (0..parties).map(|i| PartyId(format!("party{i:04}"))).collect();
    let submitter = parties[0].clone();
    let mut g = Gen { parties, store: FakeStore::new(), index: ContractIndex::new(), inputs: Vec::new(),
        nodes: 0, budget: nodes - 1 };
    let seed = Seed([7u8; 32]);
    let root_seed = derive_node_seed(&seed, 0);
    let kids = match shape {
        Shape::Wide => Kids::Leaves(nodes - 1),
        Shape::Balanced { fanout } => {
            // The smallest depth whose full tree reaches `nodes`.
            let (mut depth, mut level, mut total) = (0usize, 1usize, 1usize);
            while total < nodes { level *= fanout; total += level; depth += 1; }
            Kids::Tree { fanout, depth: depth.saturating_sub(1) }
        }
        Shape::Deep { leaves } => Kids::Chain { leaves, length: nodes },
    };
    let root = g.exercise(&root_seed, 1, &submitter, kids);
    let tx = Transaction { seed, submitters: vec![submitter], roots: vec![root] };
    let nodes = tx.preorder_nodes().len();
    Scenario { tx, store: g.store, index: g.index, inputs: g.inputs, parties: g.parties, nodes }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shape_is_valid_and_near_its_size() {
        for shape in [Shape::Wide, Shape::Balanced { fanout: 10 }, Shape::Deep { leaves: 4 }] {
            let s = scenario(shape, 1_000, 20);
            assert!((900..=1_000).contains(&s.nodes), "{shape:?}: {} nodes", s.nodes);
            assert!(matches!(altcanton_validation::validate(&s.tx, &s.store), Ok(Ok(()))),
                "{shape:?} fails Layer 1");
            let views = altcanton_validation::decompose(&s.tx, &s.index).expect("decompose");
            for v in &views {
                altcanton_validation::check_seeds_and_ids(v, LEDGER_TIME).expect("seeds and ids");
            }
        }
    }
}
