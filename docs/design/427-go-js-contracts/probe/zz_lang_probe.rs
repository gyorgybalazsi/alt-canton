//! Scratch probe for issue #427, kept beside the report and not in a crate: runs one component through admission, the
//! registry, and the counter's create and Increment.
use altcanton_execution::interp::Interpreter;
use altcanton_execution::reader::InMemoryContracts;
use altcanton_model::{fm, CodeRef, PartyId, Value};
use std::sync::Arc;

#[tokio::test]
async fn probe() {
    let path = std::env::var("PROBE_WASM").expect("PROBE_WASM");
    let bytes = std::fs::read(&path).unwrap();
    println!("PROBE size {} bytes", bytes.len());
    match altcanton_execution::admission::admit(&bytes) {
        Ok(()) => println!("PROBE admit: ok"),
        Err(r) => { println!("PROBE admit: refused: it {r}"); return; }
    }
    let interp = match Interpreter::new(vec![("counter".into(), path.clone().into())]) {
        Ok(i) => { println!("PROBE registry: ok"); i }
        Err(e) => { println!("PROBE registry: refused: {e:#}"); return; }
    };
    let alice = || Value::Party("alice".into());
    let r = interp.run_create_command(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO,
        &CodeRef::new("counter", "Counter"), fm!{"owner" => alice(), "count" => 0i64}).await;
    println!("PROBE create: {:?}", r.map(|t| t.roots));
    let r = interp.run_create_command(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO,
        &CodeRef::new("counter", "Counter"), fm!{"owner" => alice(), "count" => -1i64}).await;
    println!("PROBE create negative: {:?}", r.map(|t| t.roots));
    let package = altcanton_model::PackageId::of_bytes(&bytes);
    let mut reader = InMemoryContracts::new();
    reader.insert(package, "7#0", CodeRef::new("counter", "Counter"), fm!{"owner" => alice(), "count" => 4i64}, &["alice"], &[]);
    reader.insert(package, "9#0", CodeRef::new("counter", "Counter"), fm!{"owner" => alice(), "count" => 7i64}, &["alice"], &[]);
    reader.insert(package, "8#0", CodeRef::new("counter", "Counter"), fm!{"owner" => alice(), "count" => i64::MAX}, &["alice"], &[]);
    let interp = interp.with_reader(Arc::new(reader));
    let r = interp.run_exercise_command(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO, "7#0", "Increment", fm!{}).await;
    println!("PROBE increment: {:?}", r.map(|t| t.roots));
    let r = interp.run_exercise_command(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO, "7#0", "IncrementOther",
        fm!{"other" => Value::ContractId("9#0".into())}).await;
    println!("PROBE increment other: {:?}", r.map(|t| t.roots));
    if std::env::var_os("PROBE_MAP").is_some() {
        for _ in 0..2 {
            let r = interp.run_exercise_command(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO, "7#0", "MapOrder", fm!{}).await;
            println!("PROBE map order: {:?}", r.map(|t| t.roots));
        }
    }
    let r = interp.run_exercise_command(vec![PartyId("bob".into())], altcanton_model::Seed::ZERO, "7#0", "Increment", fm!{}).await;
    println!("PROBE increment as bob: {:?}", r.map(|t| t.roots));
    let r = interp.run_exercise_command(vec![PartyId("alice".into())], altcanton_model::Seed::ZERO, "8#0", "Increment", fm!{}).await;
    println!("PROBE increment at i64::MAX: {:?}", r.map(|t| t.roots));
}
