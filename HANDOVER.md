# Handover — alt-canton, 2026-08-20 (after the guest-dispatch codegen)

**Next task: brainstorm the typed `CodeRef` struct.** That is sub-project 2 of the guest-dispatch
work, and the pilot named it as the priority. `docs/superpowers/specs/2026-08-20-altcanton-guest-dispatch-codegen-design.md`
§14 specifies all six items; the `CodeRef` is item 2. Start with a brainstorm, not a plan — several
of its decisions are still open.

## Where the project is

Layer 3 sub-project 3b is merged (PR #17). Each participant holds its own Neo4j store and its own
projected sub-DAG. No single authoritative graph exists.

PR #19 made an empty required-authorizer set unrepresentable, closing issue #18.

**PR #20 is merged (`038eb45`): guest dispatch codegen.** A guest no longer hand-writes its dispatch
table. `counter`, `iou`, and `disclosure` each carry one `altcanton_contract::guest!` invocation, and
`probes` moved to `adversarial-guests/` where it keeps a hand-written table on purpose.

Verified on merged `main`: `cargo test --workspace -- --test-threads=1` gives **191 passed, 0 failed,
1 ignored** across 53 binaries. `cargo clippy --all-targets` adds no new warnings.

## The next task: the typed `CodeRef`

### What it is

`Template::CODE_REF` is one string with a `#` separator, by convention: `"iou#Iou"`. The pilot decided
it should be a struct reaching all the way into the model. `altcanton_model::CodeRef` becomes two
fields, `Template` declares `MODULE` and `NAME`, and `split_code_ref` dies.

### Why it was deferred, and why that paid off

The pilot chose the sequencing: macro first, then the ABI. The reason was that an ABI change would
otherwise touch four hand-written guest crates. That has now happened — three guests carry no
dispatch table, so this change touches the macro and `probes` instead.

### What the brainstorm must decide

1. **How far the struct reaches.** The pilot chose "all the way into the model", so the store, the
   proto, and `derive_contract_id` all move. Confirm the blast radius before planning.
2. **Whether `derive_contract_id` hashes two length-prefixed fields or the joined string.** Two
   fields change every contract id. That costs nothing operationally, because every `docker run` in
   the `justfile` uses `--rm` with no volume. It also closes an ambiguity: `put_lp` length-prefixes
   the joined string today, so `("a", "b#c")` and `("a#b", "c")` hash alike.
3. **Whether the WIT exports take the full code-ref or keep the bare template name.** The design
   discussion favoured the full code-ref, which deletes `Template::name()` and removes the
   module-shadowing hazard §6.2 records.
4. **Whether the error channel (item 1) lands in the same piece of work.** Both change the same seven
   export signatures and the same guests, so doing them together costs one migration instead of two.
5. **Whether the generated table switches to a `match`.** An authored `NAME` const works as a match
   pattern, which gains `unreachable_patterns` and closes the collision hazard. It also deletes
   `same_module` and its `const` assertion, because the module becomes structural.

### The measured blast radius, so you need not rediscover it

I explored this at `038eb45` before stopping. These are facts, not plans.

- **`CodeRef` is not a hand-written type.** `crates/altcanton-model/src/ids.rs:14` creates it with a
  `string_id!` macro it shares with `PartyId` and `ContractId`. A two-field struct leaves that family,
  so decide what it keeps: the macro gives `Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize`.
- **It is `#[serde(transparent)]` today**, so it serializes as a bare JSON string. A two-field struct
  changes that representation unless a manual `Serialize`/`Deserialize` keeps the joined form. Decide
  which, because it is the difference between a shallow and a deep change. `Transaction` derives
  `Serialize`/`Deserialize` and holds `CodeRef`, but I found no site that serde-serializes a
  `Transaction` — confirm that before relying on it.
- **The id derivation is one line.** `ids.rs:39` does `put_lp(&mut h, code_ref.0.as_bytes())`.
- **The Neo4j property is `template_name` and holds the whole ref.** Five places touch it:
  `altcanton-store/src/commit.rs:128` writes it, `reads.rs:69` reads it, and `reads.rs:88` plus
  `altcanton-view/src/pipeline.rs:33` list it as a reserved property name. `pipeline.rs:221` writes it
  on the projection path. The name is already a misnomer.
- **`split_code_ref` has exactly five call sites**, all in `altcanton-execution/src/interp.rs`
  (lines 39, 62, 69, 77, 154). It is defined in `wire.rs:7` and its no-separator fallback returns the
  whole string as both module and template.
- **The proto is one field**: `crates/altcanton-proto/proto/transaction.proto:18`, `string code_ref = 2`.
- **About twenty-three files name `CodeRef`**, and most are one-line test constructions like
  `CodeRef("counter#Counter".into())`. A `const fn` constructor keeps those short.

### What PR #20 leaves unguarded, for item 5 to close

Two templates in the **same** module whose `Template::name()` collide shadow each other. The worst
case is sharper than first-row-wins. Reach one through `templates:` and the other through a choice's
`Choice::Tpl`, and the two export families answer with two different Rust types for one name. It needs
an author to break the one-template-per-`code_ref` convention, and `docs/contract-language.md` records
it under Current limitations.

## What PR #20 established, worth knowing before you change it

- **The macro's safety argument is token identity, not consistency.** The four per-choice exports
  expand from one repetition variable with a byte-identical guard, and the three per-template exports
  expand from the same three groups. So divergence is not something a later edit reintroduces by
  omission. Preserve that property if you rewrite the arms.
- **The per-template set is a union**: the `templates:` list plus every listed choice's `Choice::Tpl`.
  A template with no choices reaches the exports only through the list. `disclosure`'s `Revealed` is
  that case, and omitting it would lose the contract `Reveal` creates from every projection.
- **The seven guard blocks are duplicated on purpose.** The duplication is what makes their token
  identity visually checkable. A final review recommended against consolidating them.
- **`probes` keeps a deliberately wrong table.** `Mute` omits a `controllers` row and `Naughty` adds a
  row for a type with no `Template` impl. `adversarial-guests/README.md` explains why codegen cannot
  express either.
- **The exercise path still diagnoses an unknown name one call late.** `consuming` runs first and has
  no error channel, so `controllers` rejects and names the wrong cause. Item 1 fixes it.

## Repo facts worth knowing before you touch anything

- **No CI exists.** No `.github/workflows`, and `gh pr checks` reports nothing. Every quality claim
  rests on a local run whose output you paste.
- **`altcanton-contract` is a path dependency of every guest crate.** Editing it changes all four
  `.wasm` fixtures, even for guests whose own source never changed. Expect fixture churn from any edit
  to that crate, and do not read it as a mistake.
- `cargo fmt --check` fails on 422 diffs across the workspace. That is pre-existing compact style, not
  drift. Do not "fix" it.
- **Never run `cargo clippy --fix` on `altcanton-contract`.** It suggests rewriting the macro's
  `crate::bindings` to `$crate::bindings`, which would break every guest. An
  `#[allow(clippy::crate_in_macro_def)]` with a comment is why the crate is clippy-clean.
- Pre-existing clippy warnings live in `altcanton-view`, `altcanton-ledger`, and the
  `altcanton-execution` tests. Flag only new ones.
- Guest crates are standalone, outside the workspace. Three sit under `example-contracts/` and
  `probes` sits under `adversarial-guests/`. Rebuild every fixture with `just build-contracts` from
  the repo root. Use absolute paths in manual commands — a persisting shell `cd` has cost time here.
- The Docker-backed suites are slow: `altcanton-view/tests/pipeline.rs` and
  `altcanton-store/tests/integration.rs` take about 110 seconds each. Always pass
  `-- --test-threads=1`, because testcontainers contend in parallel.
- The two long-running Neo4j containers (`altcanton-neo4j-alice`, `-bob`) hold Layer 3 demo data. All
  `docker run` invocations use `--rm` with no volume, so nothing survives a container stop.
- **`just demo-layer3` appends to those databases.** `bootstrap()` only creates constraints and never
  clears data, so restart the containers for a clean run. The demo's guide port and both store URIs
  are overridable (`GUIDE_PORT`, `ALICE_STORE_URI`, `BOB_STORE_URI`), which is how to run it in
  isolation without disturbing an existing setup.

## Process lessons from this session, worth carrying

- **Reviewer subagents go idle without delivering their verdict.** Five of six review deliveries
  failed when the reviewer was asked to report in its reply alone. Implementer seats, which write a
  report *file* and then reply short, delivered every time. Require a report file from every reviewer.
- **Never commit while an implementer is live.** `git mv` stages immediately, so a controller commit
  during a live task swallowed that task's renames. Staging one path explicitly does not protect you,
  because the index is not yours alone.
- **Re-extract a task brief after any plan edit.** A brief extracted earlier is stale, and one of them
  still told an implementer to treat a correct result as a failure.
- **Measure a number at the moment you cite it.** Implementers correctly challenged three figures I
  supplied. Each was measured before a commit that changed it.
- **The demos are the only consumers of two fixtures that no test runs.** Running the Layer 3 demo
  exercised all four silent fall-through exports through the real pipeline, which the unit tests
  cannot do.

## Housekeeping

- The merged branch `feature/guest-dispatch-codegen` still exists locally and on the remote. It is
  fully contained in `main` via PR #20 and is safe to delete.

## Artifacts

- Spec: `docs/superpowers/specs/2026-08-20-altcanton-guest-dispatch-codegen-design.md` (§14 is the
  sub-project 2 backlog)
- Plan: `docs/superpowers/plans/2026-08-20-altcanton-guest-dispatch-codegen.md`
- Contract-author reference: `docs/contract-language.md`
- Adversarial rig: `adversarial-guests/README.md`
- Graph queries and the Layer 3 demo walkthrough: `docs/demo-cypher.md`
- Theory: `docs/theory/ledger-model-foundations.md`
