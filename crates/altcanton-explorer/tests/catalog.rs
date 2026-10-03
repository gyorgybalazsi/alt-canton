//! The compiled-in catalog against the committed components: every entry is confirmed, and each
//! way an entry can be wrong drops that entry alone, with a line saying why.

use altcanton_explorer::{catalog, InterpHandle};
use altcanton_explorer_api::{Catalog, ChoiceDesc, FieldDesc, FieldType, TemplateDesc};
use std::path::PathBuf;

fn components() -> Vec<(String, PathBuf)> {
    let dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../altcanton-execution/tests/fixtures"));
    ["counter", "iou", "disclosure", "token", "market"].iter()
        .map(|m| (m.to_string(), dir.join(format!("{m}.wasm")))).collect()
}

fn choices(c: &Catalog) -> Vec<String> {
    c.templates.iter().flat_map(|t| t.choices.iter().map(move |ch| format!("{}:{}#{}", t.module, t.name, ch.name)))
        .collect()
}

#[tokio::test]
async fn the_examples_catalog_is_confirmed_whole() {
    let interp = InterpHandle::spawn(components()).unwrap();
    let raw = catalog::parse(catalog::EXAMPLES).unwrap();
    let (checked, problems) = catalog::verify(raw.clone(), &interp).await;
    assert_eq!(problems, Vec::<String>::new());
    assert_eq!(checked, raw);
    assert_eq!(choices(&checked).len(), 9);
}

#[tokio::test]
async fn a_wrong_entry_is_dropped_and_named() {
    let interp = InterpHandle::spawn(components()).unwrap();
    let field = |name: &str, ty| FieldDesc { name: name.into(), ty };
    let choice = |name: &str, consuming, fields| ChoiceDesc { name: name.into(), consuming, fields };
    let shared = || vec![field("owner", FieldType::Party), field("watcher", FieldType::Party),
        field("amount", FieldType::Int)];
    let raw = Catalog { templates: vec![
        TemplateDesc { module: "disclosure".into(), name: "Shared".into(), fields: shared(), choices: vec![
            choice("Archive", true, vec![]),
            // The component says Archive consumes.
            choice("Archive", false, vec![]),
            // No such choice.
            choice("Transfer", true, vec![field("to", FieldType::Party)]),
        ] },
        TemplateDesc { module: "disclosure".into(), name: "Private".into(),
            fields: vec![field("owner", FieldType::Party), field("amount", FieldType::Int)], choices: vec![
            // Reveal's field is `to`.
            choice("Reveal", true, vec![field("recipient", FieldType::Party)]),
            // `to` is a party, which travels as text, not an integer.
            choice("Reveal", true, vec![field("to", FieldType::Int)]),
        ] },
        // No component serves this package.
        TemplateDesc { module: "nowhere".into(), name: "T".into(), fields: vec![], choices: vec![
            choice("C", false, vec![]),
        ] },
    ] };
    let (checked, problems) = catalog::verify(raw, &interp).await;
    assert_eq!(choices(&checked), ["disclosure:Shared#Archive"]);
    assert_eq!(problems.len(), 5, "{problems:#?}");
    assert!(problems[0].contains("consuming is false, the component true"), "{}", problems[0]);
    assert!(problems[1].starts_with("disclosure#Shared#Transfer"), "{}", problems[1]);
    assert!(problems[2].contains("Reveal: the fields do not decode"), "{}", problems[2]);
    assert!(problems[3].contains("Reveal: the fields do not decode"), "{}", problems[3]);
    assert!(problems[4].contains("no component serves package nowhere"), "{}", problems[4]);
}
