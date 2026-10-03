//! The choice catalog: which choices a client can exercise on each template, with their fields.
//!
//! **The contract interface lists no choices**, so a catalog is a file the operator supplies, and
//! `catalogs/examples.json` covers this repository's example packages. **Nothing in a file is
//! trusted to be right.** [`verify`] asks the loaded components about every entry and keeps only
//! what they confirm, so a stale catalog shows fewer choices rather than offering one the
//! participant would reject.

use crate::InterpHandle;
use altcanton_explorer_api::{Catalog, FieldDesc, FieldType, TemplateDesc};
use altcanton_model::{CodeRef, FieldMap, Scalar};

/// The catalog for this repository's example packages, compiled in.
pub const EXAMPLES: &str = include_str!("../catalogs/examples.json");

pub fn parse(json: &str) -> Result<Catalog, String> {
    serde_json::from_str(json).map_err(|e| format!("the catalog is not valid: {e}"))
}

/// A payload of well-typed placeholders, one per field. The guest decodes it, which is what fails
/// on a field name or a type the catalog got wrong; no export it reaches reads the values.
fn placeholder(fields: &[FieldDesc]) -> FieldMap {
    FieldMap(fields.iter().map(|f| {
        let v = match f.ty {
            FieldType::Int => Scalar::Int(1),
            FieldType::Bool => Scalar::Bool(true),
            FieldType::Text => Scalar::Str("text".into()),
            FieldType::Party => Scalar::Str("explorer-check".into()),
            FieldType::ContractId => Scalar::Str("explorer-check".into()),
            FieldType::Timestamp => Scalar::Timestamp(0),
        };
        (f.name.clone(), v)
    }).collect())
}

/// `catalog` with every choice the components do not confirm removed, and one line per removal.
///
/// A choice is confirmed when its component reports the catalog's consuming flag for it, and its
/// `controllers` export decodes the template's and the choice's placeholder payloads. **A
/// template whose package no component serves is removed whole**, since nothing can exercise it.
pub async fn verify(catalog: Catalog, interp: &InterpHandle) -> (Catalog, Vec<String>) {
    let mut problems = Vec::new();
    let mut templates = Vec::new();
    for t in catalog.templates {
        let code_ref = CodeRef::new(t.module.clone(), t.name.clone());
        let contract_arg = placeholder(&t.fields);
        let mut choices = Vec::new();
        let mut missing_module = false;
        for c in t.choices {
            let (cr, ch) = (code_ref.clone(), c.name.clone());
            let consuming = interp.run(move |i| i.consuming(&cr, &ch)).await;
            let consuming = match consuming {
                Ok(Ok(b)) => b,
                Ok(Err(altcanton_execution::interp::ExErr::MissingModule(m))) => {
                    missing_module = true;
                    problems.push(format!("{code_ref}: no component serves package {m}"));
                    break;
                }
                Ok(Err(e)) => { problems.push(format!("{code_ref}#{}: {e:?}", c.name)); continue; }
                Err(e) => { problems.push(e); continue; }
            };
            if consuming != c.consuming {
                problems.push(format!("{code_ref}#{}: the catalog says consuming is {}, the component {consuming}",
                    c.name, c.consuming));
                continue;
            }
            let (cr, ca, ch, arg) = (code_ref.clone(), contract_arg.clone(), c.name.clone(), placeholder(&c.fields));
            match interp.run(move |i| i.controllers(&cr, &ca, &ch, &arg)).await {
                Ok(Ok(_)) => choices.push(c),
                Ok(Err(e)) => problems.push(format!("{code_ref}#{}: the fields do not decode: {e:?}", c.name)),
                Err(e) => problems.push(e),
            }
        }
        if !missing_module {
            templates.push(TemplateDesc { choices, ..t });
        }
    }
    (Catalog { templates }, problems)
}
