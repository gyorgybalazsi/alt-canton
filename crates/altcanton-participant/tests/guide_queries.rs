//! The Layer 3 guide's queries and the doc's copies must not drift apart.
//!
//! The same SurrealQL reaches a reader two ways. `crates/altcanton-participant/examples/demo_network.rs`
//! prints it as its guide when it finishes, and `docs/demo-surrealql.md` prints it for
//! anyone who is not running the demo. Nothing kept the two in step, and one query had already
//! drifted: `contracts_held` wrapped differently in each copy. See issue #23 item 3.
//!
//! `examples/guide/*.surql` is now the single source. The demo includes each file, and the doc
//! quotes it. This test fails when the doc's Layer 3 section no longer holds a file's text.
//!
//! It checks containment rather than equality on purpose. A doc block may open with a `--` comment
//! line that the printed guide does not need, because the printed guide carries its explanation in prose
//! beside the query.

const DOC: &str = include_str!("../../../docs/demo-surrealql.md");

/// Where the participant-store half of the document begins. Only this half describes what the demo's
/// guide shows, and `ledger.surql` also appears in the Layer 1/2 half, which is a different store.
const LAYER3_HEADING: &str = "# Layer 3: participant stores";

/// Every query the demo's guide serves, by the file it comes from.
const SHARED: &[(&str, &str)] = &[
    ("ledger", include_str!("../examples/guide/ledger.surql")),
    ("contracts_held", include_str!("../examples/guide/contracts_held.surql")),
    ("divulged_events", include_str!("../examples/guide/divulged_events.surql")),
    ("transaction_structure", include_str!("../examples/guide/transaction_structure.surql")),
    ("who_sees_what", include_str!("../examples/guide/who_sees_what.surql")),
    ("progress", include_str!("../examples/guide/progress.surql")),
];

fn layer3_section() -> &'static str {
    let start = DOC
        .find(LAYER3_HEADING)
        .unwrap_or_else(|| panic!("docs/demo-surrealql.md has no {LAYER3_HEADING:?} heading"));
    &DOC[start..]
}

#[test]
fn every_guide_query_appears_verbatim_in_the_docs_layer_3_section() {
    let section = layer3_section();
    for (name, query) in SHARED {
        let query = query.trim_end();
        assert!(
            section.contains(query),
            "docs/demo-surrealql.md's Layer 3 section no longer holds the query in \
             crates/altcanton-participant/examples/guide/{name}.surql.\n\
             The .surql file is the source. Update the doc's block to match it:\n\n{query}\n"
        );
    }
}

/// Guards the test above. A query appearing twice in the section would let one copy drift while
/// `contains` kept passing on the other. `ledger.surql` appears in the Layer 1/2 half as well, and
/// that copy describes a different store, so the count is deliberately taken over this half alone.
#[test]
fn no_guide_query_appears_twice_in_the_docs_layer_3_section() {
    let section = layer3_section();
    for (name, query) in SHARED {
        let count = section.matches(query.trim_end()).count();
        assert_eq!(
            count, 1,
            "{name}.surql appears {count} times in the Layer 3 section of docs/demo-surrealql.md, \
             want exactly 1"
        );
    }
}
