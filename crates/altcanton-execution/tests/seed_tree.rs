use altcanton_execution::interp::{Command, Interpreter};
use altcanton_execution::testing::fixture_package;
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::fieldmap::canonical_bytes;
use altcanton_model::transaction::Action;
use altcanton_model::{derive_contract_id, derive_node_seed, CodeRef, PartyId, Seed};
use altcanton_model::fm;
use std::sync::Arc;

fn counter(count: i64) -> altcanton_model::FieldMap { fm!{"owner" => altcanton_model::Value::Party("alice".into()), "count" => count} }

/// The two contracts `IncrementOther` needs: the one it is exercised on, and the
/// one its body reaches.
fn reader() -> InMemoryContracts {
    let mut r = InMemoryContracts::new();
    r.insert(fixture_package("counter"), "5#0", CodeRef::new("counter", "Counter"), counter(0), &["alice"], &[]);
    r.insert(fixture_package("counter"), "6#0", CodeRef::new("counter", "Counter"), counter(40), &["alice"], &[]);
    r
}

fn interp() -> Interpreter {
    Interpreter::new(vec![("counter".into(), "tests/fixtures/counter.wasm".into())]).unwrap()
        .with_reader(Arc::new(reader()))
}

/// Two exercises deep, then a create. Its id must re-derive from the transaction
/// seed by walking three positions, which is what a Layer 3 recipient will do with
/// nothing but the subtree it was sent.
///
/// The party sets and arguments are read off the produced action rather than
/// written out here. The test then depends on the seed derivation alone, and a
/// change to the counter guest's signatories cannot make it red.
#[tokio::test]
async fn a_nested_creates_id_walks_the_seed_tree() {
    let tx = interp()
        .run_exercise_command(vec![PartyId("alice".into())], Seed::ZERO, "5#0", "IncrementOther", fm!{"other" => altcanton_model::Value::ContractId("6#0".into())}).await.unwrap();

    let outer = match &tx.roots[0] { Action::Exercise(e) => e, _ => panic!("expected outer exercise") };
    let inner = match &outer.consequences[0] { Action::Exercise(e) => e, _ => panic!("expected nested exercise") };
    let created = match &inner.consequences[0] { Action::Create(c) => c, _ => panic!("expected nested create") };

    let outer_seed = derive_node_seed(&Seed::ZERO, 0);
    let inner_seed = derive_node_seed(&outer_seed, 0);
    let create_seed = derive_node_seed(&inner_seed, 0);
    let expected = derive_contract_id(&altcanton_model::derive_salt(&create_seed), 0, &created.package, &created.code_ref,
        &canonical_bytes(&created.arguments), &created.signatories, &created.observers);
    assert_eq!(created.contract_id, expected);
}

/// The property §6.4 exists for: a party holding the finished transaction, and
/// nothing else, re-derives every contract id inside it. `preorder_nodes` already
/// carries what the walk needs — each node's parent and its position among its
/// siblings.
///
/// The transaction's shape is chosen, not incidental. It opens with a fetch, so a
/// create sits behind a sibling that is not a create. It carries four roots, so a
/// node sits at a position other than 0. Measured: without the fetch this test
/// missed a builder that counted only creates, and with one chain of roots it
/// missed a builder pinned to position 0.
///
/// The `creates` count is the second guard. Without it a transaction holding no
/// create would pass by reaching no assertion at all.
#[tokio::test]
async fn every_id_re_derives_from_the_transaction_alone() {
    let tx = interp().run_commands(vec![PartyId("alice".into())], Seed::ZERO, &[
        Command::Fetch { target: "6#0".into(), interface: None },
        Command::Create { code_ref: CodeRef::new("counter", "Counter"), args: counter(0) },
        Command::Create { code_ref: CodeRef::new("counter", "Counter"), args: counter(7) },
        Command::Exercise { target: "5#0".into(), code_ref: None,
            choice: "IncrementOther".into(), arg: fm!{"other" => altcanton_model::Value::ContractId("6#0".into())}, interface: None },
    ]).await.unwrap();

    let mut seeds: Vec<Seed> = Vec::new();
    let mut creates = 0;
    for n in tx.preorder_nodes() {
        // `preorder_nodes` yields nodes in index order, so `seeds[i]` is node `i`.
        assert_eq!(n.index, seeds.len(), "preorder_nodes is not in index order");
        let parent_seed = match n.parent { None => tx.seed, Some(i) => seeds[i] };
        seeds.push(derive_node_seed(&parent_seed, n.child_pos as u32));
        if let Action::Create(c) = n.action {
            creates += 1;
            let expected = derive_contract_id(&altcanton_model::derive_salt(&seeds[n.index]), 0, &c.package, &c.code_ref,
                &canonical_bytes(&c.arguments), &c.signatories, &c.observers);
            assert_eq!(c.contract_id, expected, "create at preorder index {}", n.index);
        }
    }
    assert_eq!(creates, 3, "two root creates and the one the exercise body makes");
}
