# Typed `CodeRef` Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the `#`-joined `CodeRef` string with a two-field struct that reaches the model, the proto, the store, the WIT ABI and the guests. Delete every parse. Turn the generated dispatch table into a `match`, and make the template list type-level so two Rust types can no longer answer for one code ref.

**Architecture:** `altcanton_model::CodeRef { module, name }` replaces the `string_id!` newtype. `derive_contract_id` hashes two length-prefixed fields. The proto carries a `CodeRef` message. `Created` nodes carry `template_module` and `template_name`. The WIT world carries `record code-ref`, so `split_code_ref` and `Template::name()` both die. `altcanton-contract` gains `str_eq`, `count_pair`, `count_triple` and a marker trait `Listed`; the `guest!` macro emits seven `match` expressions plus four `const`-evaluated guards.

**Tech Stack:** Rust edition 2024, MSRV 1.93. `cargo-component` 0.21.1 with wit-bindgen 0.41.0 for the guests. neo4rs 0.8, prost/tonic, wasmtime 45. No new dependency.

**Spec:** `docs/superpowers/specs/2026-08-20-altcanton-typed-code-ref-design.md`

## Global Constraints

- **Never commit to `main`.** Work on `feature/typed-code-ref`. The pilot merges.
- **Stage files explicitly.** Use `git add <path>`. Never `git add -A` or `git add .`.
- **Do not reformat.** `cargo fmt --all --check` reports 450 diffs across 67 files on this branch tip. That is the repo's compact style, not drift. Never run `cargo fmt`.
- **Commit trailer, exactly:** `Co-Authored-By: Claude Opus 5 (1M context) <noreply@anthropic.com>`
- **Docker must run** for the Neo4j-backed suites. Always pass `-- --test-threads=1` to workspace test runs, because testcontainers contend in parallel.
- **Guest crates are outside the workspace.** Rebuild the fixtures with `just build-contracts` from the repo root, which runs `cargo component build --release` and copies each artifact into `crates/altcanton-execution/tests/fixtures/`. Use absolute paths in any manual command; a persisting shell `cd` has cost time in this repo before.
- **Never run `cargo clippy --fix` on `altcanton-contract`.** It suggests rewriting the macro's `crate::bindings` to `$crate::bindings`, which breaks every guest.
- **Pre-existing clippy warnings** live in `altcanton-view`, `altcanton-ledger`, and the `altcanton-execution` tests. Flag only new ones.
- **No CI exists.** Every quality claim rests on a local run whose output you paste.
- **The workspace does not compile between Task 1 and Task 6.** That is by design, and each task below states its own exit criterion instead. Do not "fix" an unrelated crate to make a build green ahead of its task.

## Answered before the plan starts

Two questions the earlier drafts left open are now measured, so no task has to stop and decide.

**neo4rs 0.8 errors on a null column** (spec §10 item 9). `Row::get` (`neo4rs-0.8.0/src/row.rs:163`) delegates to `BoltMap::get` (`src/types/map.rs:45`); `String`'s `deserialize_string` (`src/types/serde/typ.rs:425-479`) has no arm for `BoltType::Null` and falls through to `unexpected` (`:768`), which returns `Err`. Measured against the workspace's own resolved 0.8.0: a null column gives `Err(InvalidType { received: Unit, expected: "a string" })` and an absent column `Err(NoSuchProperty)`. So the two-column read of §5.3 gives `StoreError::Backend` for a node with no `template_module`, and §8.3's "loud" claim holds.

**`#[deny(unreachable_patterns)]` inside the macro would be inert** (spec §7.5, §10 item 5). rustc suppresses that lint for code expanded from a macro defined in another crate, and every guest is another crate. Measured in a two-crate probe: two listed templates with equal `MODULE` and `NAME` compiled clean and dispatched to the first. It stays silent under `--force-warn`, under `#![deny(..)]` at the guest's crate root, and for duplicate literal patterns with no consts. So the collision guard is a `const` assertion, not a lint. Task 7 Step 4 writes it that way; do not "simplify" it back to the attribute.

---

## File Structure

This change creates no file. Everything below is modified.

**Modified**

| File | Change |
|---|---|
| `crates/altcanton-model/src/ids.rs` | `CodeRef` becomes a two-field struct with `new` and `Display`; `derive_contract_id` hashes two fields; five tests |
| `crates/altcanton-model/src/transaction.rs` | One test construction |
| `crates/altcanton-proto/proto/transaction.proto` | A file-scope `CodeRef` message; `Create.code_ref` becomes it |
| `crates/altcanton-proto/src/codec.rs` | Encode and decode the message |
| `crates/altcanton-proto/tests/codec_round_trip.rs` | Three `Some(..)` wrappers; three model-side constructions; four new tests |
| `crates/altcanton-store/src/commit.rs` | `RESERVED_CREATED`; write two properties |
| `crates/altcanton-store/src/reads.rs` | Two `RETURN` columns; `ContractRow::code_ref` typed; use `RESERVED_CREATED` |
| `crates/altcanton-store/tests/integration.rs` | Twelve constructions; two typed assertions; two tests gain assertions; one gains a case; one is new |
| `crates/altcanton-view/src/pipeline.rs` | `RESERVED` gains `template_module`; write two properties |
| `crates/altcanton-view/tests/pipeline.rs` | One assertion, one raw-Cypher read, one key list, four constructions |
| `crates/altcanton-view/tests/e2e_multi_participant.rs` | Two constructions |
| `crates/altcanton-testkit/src/lib.rs` | Three constructions |
| `crates/altcanton-validation/src/{authorization,consistency,projection}.rs` | Eleven test constructions |
| `crates/altcanton-validation/tests/partial_view.rs` | Two constructions |
| `crates/altcanton-ledger/examples/demo.rs`, `tests/end_to_end.rs`, `tests/success_criteria.rs` | Eight constructions |
| `crates/altcanton-execution/wit/contract.wit` | `record code-ref`; seven exports and one import take it |
| `crates/altcanton-execution/src/wire.rs` | `split_code_ref` out, `to_wit`/`from_wit` in |
| `crates/altcanton-execution/src/interp.rs` | Six signatures; five parse sites; two re-wraps; `Command::Create` |
| `crates/altcanton-execution/src/host.rs` | The `create` import takes the record |
| `crates/altcanton-execution/src/neo4j.rs` | The `String`-to-`CodeRef` wrap goes away |
| `crates/altcanton-execution/src/reader.rs` | `insert` takes a `CodeRef` |
| `crates/altcanton-execution/src/builder.rs` | Five test constructions |
| `crates/altcanton-execution/tests/*.rs` | Call sites; `toolchain.rs` also changes one `Host` method |
| `crates/altcanton-execution/examples/demo.rs` | Three call sites |
| `crates/altcanton-participant/tests/apply_loop.rs` | One construction |
| `crates/altcanton-participant/examples/demo_layer3.rs` | Five sites; one deliberately unchanged |
| `crates/altcanton-contract/src/lib.rs` | `Template::MODULE`/`NAME`; `Ledger::create`; `str_eq`; `Listed`; one test |
| `crates/altcanton-contract/src/guest.rs` | The macro becomes seven matches plus three guards; rustdoc; tests |
| `crates/altcanton-contract/src/bindings.rs` | The stand-in gains `CodeRef` and seven signatures |
| `example-contracts/{counter,iou,disclosure}/src/lib.rs` | `CODE_REF` becomes `MODULE` and `NAME` |
| `adversarial-guests/probes/src/lib.rs` | Two `Template` impls, arm keys, `HostLedger::create`, the `Naughty` record |
| `crates/altcanton-execution/tests/fixtures/*.wasm` | All four rebuilt |
| `example-contracts/*/src/bindings.rs`, `adversarial-guests/probes/src/bindings.rs` | All four regenerated |
| `docs/contract-language.md` | Six places |
| `docs/demo-cypher.md` | Nine places |
| `CHANGELOG.md`, `HANDOVER.md` | One entry; a rewrite |

---

## Task 1: The model type

**Files:**
- Modify: `crates/altcanton-model/src/ids.rs`
- Modify: `crates/altcanton-model/src/transaction.rs:108`
- Test: `crates/altcanton-model/src/ids.rs` (its existing `mod tests`)

**Interfaces:**
- Consumes: nothing. `altcanton-model` is a leaf crate.
- Produces: `CodeRef { module: String, name: String }`, `CodeRef::new`, `impl Display for CodeRef`, and a `derive_contract_id` that hashes two length-prefixed fields. Every other task consumes them.

**Exit criterion:** `cargo test -p altcanton-model` passes. Every other crate fails to compile, which is expected and stated in the Global Constraints.

- [ ] **Step 1: Write the failing tests first**

Add to `ids.rs`'s `mod tests`. They cannot compile yet, which is the point.

```rust
#[test]
fn code_ref_new_and_display() {
    let cr = CodeRef::new("iou", "Iou");
    assert_eq!(cr.module, "iou");
    assert_eq!(cr.name, "Iou");
    assert_eq!(cr.to_string(), "iou#Iou");
}

#[test]
fn code_ref_serializes_as_two_fields() {
    let cr = CodeRef::new("m", "T");
    let json = serde_json::to_string(&cr).unwrap();
    assert_eq!(json, r#"{"module":"m","name":"T"}"#);
    assert_eq!(serde_json::from_str::<CodeRef>(&json).unwrap(), cr);
}

/// §2.1: the joined string could not tell these two apart. Two length-prefixed
/// fields can.
#[test]
fn split_position_changes_the_id() {
    let seed = Seed([7u8; 32]);
    let a = canon(json!({"amount": 5}));
    let sigs = [PartyId("alice".into())];
    assert_ne!(
        derive_contract_id(&seed, 0, &CodeRef::new("a", "b#c"), &a, &sigs, &[]),
        derive_contract_id(&seed, 0, &CodeRef::new("a#b", "c"), &a, &sigs, &[]),
    );
}

#[test]
fn module_alone_and_name_alone_each_change_the_id() {
    let seed = Seed([7u8; 32]);
    let a = canon(json!({"amount": 5}));
    let sigs = [PartyId("alice".into())];
    let base = derive_contract_id(&seed, 0, &CodeRef::new("m", "T"), &a, &sigs, &[]);
    assert_ne!(base, derive_contract_id(&seed, 0, &CodeRef::new("n", "T"), &a, &sigs, &[]));
    assert_ne!(base, derive_contract_id(&seed, 0, &CodeRef::new("m", "U"), &a, &sigs, &[]));
}

/// Pins the byte format for sub-project 3d. The literal is captured from the
/// first green run: it cannot prove the field order is right, only that no
/// later edit changes it. See the spec, §4.2 and §9.1.
#[test]
fn derive_contract_id_byte_format_is_pinned() {
    let id = derive_contract_id(
        &Seed([7u8; 32]), 0, &CodeRef::new("m", "Iou"),
        &canon(json!({"amount": 5})), &[PartyId("alice".into())], &[],
    );
    assert_eq!(id.0, "70189aa00648902c5e71382d6a9c21abab7babbcf01d0e5c711b392eea870bfd");
}
```

- [ ] **Step 2: Change the type**

In `ids.rs`, remove `string_id!(CodeRef);` from line 14 and add the struct. Keep the `string_id!` macro; `PartyId` and `ContractId` still use it.

```rust
/// Names one template: the package that defines it, and its name in that
/// package. Two fields rather than one `#`-joined string, so the id derivation
/// commits to where the parts divide (§2.1) and no layer parses.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct CodeRef { pub module: String, pub name: String }

impl CodeRef {
    /// Module first, then name. `CodeRef::new("iou", "Iou")` names template
    /// `Iou` in package `iou`.
    pub fn new(module: impl Into<String>, name: impl Into<String>) -> Self {
        Self { module: module.into(), name: name.into() }
    }
}

/// Renders `module#name`, for messages and log lines. One-way: nothing parses
/// it back, and there is deliberately no `FromStr`.
impl std::fmt::Display for CodeRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}#{}", self.module, self.name)
    }
}
```

- [ ] **Step 3: Hash two fields**

Replace `ids.rs:39`'s single `put_lp` with two, and update the doc comment's formula.

```rust
/// Authenticated, content-addressed contract id (§4.1):
/// `SHA-256(DS ‖ seed ‖ create_index ‖ module ‖ name ‖ args_canonical ‖ sigs ‖ obs)`,
/// hex-rendered. Party sets are sorted (they are sets). All variable-length
/// fields are length-prefixed, so the module/name split is committed to.
```

```rust
    put_lp(&mut h, code_ref.module.as_bytes());
    put_lp(&mut h, code_ref.name.as_bytes());
```

- [ ] **Step 4: Move the existing constructions**

Five `CodeRef("m#Iou".into())` sites become `CodeRef::new("m", "Iou")`: `ids.rs` lines 88, 98, 107, 117, and `transaction.rs:108` (`CodeRef("mod#Iou".into())` becomes `CodeRef::new("mod", "Iou")`).

- [ ] **Step 5: Capture the golden hex and verify**

Run `cargo test -p altcanton-model 2>&1 | tail -20`.

The golden literal above was measured by writing this task's code and reading the failure: `70189aa00648902c5e71382d6a9c21abab7babbcf01d0e5c711b392eea870bfd`. If your run disagrees, the derivation differs from this plan's — do not paste over it. Find the difference first: the order is `put_lp(module)` then `put_lp(name)`, and nothing else about the hash changes.

Paste the full `test result` line into the task report.

Expected: 12 `ids.rs` tests — seven pre-existing plus five added here — alongside the `fieldmap`, `nonempty` and `transaction` tests.

---

## Task 2: The proto and the codec

**Files:**
- Modify: `crates/altcanton-proto/proto/transaction.proto:16-22`
- Modify: `crates/altcanton-proto/src/codec.rs:98` and `:124`
- Test: `crates/altcanton-proto/tests/codec_round_trip.rs`

**Interfaces:**
- Consumes: Task 1's `CodeRef`.
- Produces: `altcanton_proto::transaction::CodeRef` (a file-scope message, so `tx::CodeRef` in the library and `pb::CodeRef` in the tests). Task 6 consumes the codec through `altcanton-participant`.

**Exit criterion:** `cargo test -p altcanton-proto` passes.

- [ ] **Step 1: Write the failing tests**

Four new tests in `codec_round_trip.rs`. The two directional ones exist because a round-trip test cannot fail on a symmetric field swap (spec §9.1).

The file imports only `altcanton_proto::codec::{decode_bytes, encode_bytes, CodecError}` (line 3) and aliases the proto module as `pb` (line 4). So write `altcanton_proto::codec::decode(..)` and `altcanton_proto::codec::encode(..)` in full, as the existing tests do at lines 165, 195 and 214, or add `codec` to the import. Do not shadow the `pb` alias with a local binding named `pb`.

```rust
/// Directional: pins which wire field is the module. A round-trip test passes
/// under a symmetric swap, so it cannot cover this.
#[test]
fn decode_reads_module_from_the_module_field() {
    let create = pb::Create {
        contract_id: "c0".into(),
        code_ref: Some(pb::CodeRef { module: "m".into(), name: "T".into() }),
        signatories: vec!["alice".into()],
        observers: vec![],
        arguments: vec![],
    };
    let tx = pb::Transaction { seed: vec![0u8; 32], submitters: vec!["alice".into()],
        roots: vec![pb::Action { kind: Some(pb::action::Kind::Create(create)) }] };
    let model = altcanton_proto::codec::decode(&tx).unwrap();
    let Action::Create(c) = &model.roots[0] else { panic!("expected a create") };
    assert_eq!(c.code_ref, CodeRef::new("m", "T"));
}

#[test]
fn encode_writes_module_to_the_module_field() {
    // Fixture shape: copy `empty_args_round_trip`'s at codec_round_trip.rs:44-51,
    // with CodeRef::new("m", "T").
    let tx = Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create {
            contract_id: ContractId("c0".into()),
            code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())),
            observers: vec![],
            arguments: serde_json::json!({}),
        })],
    };
    let out = altcanton_proto::codec::encode(&tx).unwrap();
    let Some(pb::action::Kind::Create(c)) = &out.roots[0].kind else { panic!("expected a create") };
    assert_eq!(c.code_ref.as_ref().unwrap().module, "m");
    assert_eq!(c.code_ref.as_ref().unwrap().name, "T");
}

/// proto3 makes a message field optional on the wire. The fixture keeps one
/// signatory on purpose: `proto_to_action`'s Create arm is a struct literal
/// evaluated in field order, so `code_ref` is checked before `signatories`.
#[test]
fn a_create_with_no_code_ref_is_rejected_on_decode() {
    /* code_ref: None, signatories: vec!["alice".into()] */
    assert_eq!(altcanton_proto::codec::decode(&tx), Err(CodecError::MissingField("Create.code_ref")));
}

/// Pins the accept the spec records in §8.2. Conformance is the only thing
/// that can detect a code ref naming code that does not exist, and Layer 3
/// sub-project 3b does not re-interpret. So the codec does not check this, and
/// this test makes a later change to that visible in a diff.
#[test]
fn an_empty_module_and_name_decode_successfully() {
    // Same fixture as the decode test above, with
    // `code_ref: Some(pb::CodeRef { module: String::new(), name: String::new() })`
    // and `signatories: vec!["alice".into()]`, so the empty pair is the only thing
    // under test. An empty signatory set would report EmptyPartySet instead.
    let model = altcanton_proto::codec::decode(&tx).unwrap();
    let Action::Create(c) = &model.roots[0] else { panic!("expected a create") };
    assert_eq!(c.code_ref, CodeRef::new("", ""));
}
```

- [ ] **Step 2: Change the proto**

```proto
message CodeRef { string module = 1; string name = 2; }
message Create {
  string contract_id = 1;
  CodeRef code_ref = 2;
  repeated string signatories = 3;
  repeated string observers = 4;
  repeated FieldEntry arguments = 5;   // lowered field-map (dotted keys)
}
```

File scope, not nested inside `Create`, so a later `Exercise` or `Fetch` can reuse the type. Field 2 keeps its wire type and changes its meaning; the spec's §5.2 records the same-build assumption that makes that safe.

- [ ] **Step 3: Change the codec**

`codec.rs:98` (encode) writes the message; `codec.rs:124` (decode) reads it and reports the existing `MissingField` variant.

```rust
            code_ref: Some(tx::CodeRef {
                module: c.code_ref.module.clone(),
                name: c.code_ref.name.clone(),
            }),
```

```rust
            code_ref: {
                let cr = c.code_ref.as_ref().ok_or(CodecError::MissingField("Create.code_ref"))?;
                CodeRef::new(cr.module.clone(), cr.name.clone())
            },
```

Keep `code_ref` in its current position in the struct literal, which is second. That ordering is why a `code_ref: None` fixture reports `MissingField` rather than `EmptyPartySet` when the signatory set is also empty. Step 1's third test does not rely on it — it keeps one signatory, so only one check can fail — but a later fixture might.

- [ ] **Step 4: Move the existing literals, on both sides of the codec**

Three **proto-side** literals build a `pb::Create` with `code_ref: "m#T".into()` or `"mod#Iou".into()`: `codec_round_trip.rs:90`, `:108` and `:158`. Each becomes `code_ref: Some(pb::CodeRef { module: .., name: .. })`, because proto3 makes a message field an `Option`.

Three **model-side** constructions build the model `Create` and are easy to miss, because they look nothing like the others: `codec_round_trip.rs:16`, `:46` and `:136`, each `CodeRef("m#T".into())`. Each becomes `CodeRef::new("m", "T")`. Without them this task's exit criterion cannot hold.

Do not change what any of those six tests assert.

- [ ] **Step 5: Verify**

`cargo test -p altcanton-proto 2>&1 | tail -15`. Paste the `test result` line.

---

## Task 3: The store and the view together

The spec's §12 item 1 names this coupling. `Neo4jStore::resolve_contract` is one reader with two writers, `commit.rs:128` in `altcanton-store` and `pipeline.rs:221` in `altcanton-view`. Splitting them across two tasks makes `crates/altcanton-view/tests/pipeline.rs:176` fail for a reason that looks unrelated. So both writers and the reader change here.

**Files:**
- Modify: `crates/altcanton-store/src/commit.rs`, `crates/altcanton-store/src/reads.rs`
- Modify: `crates/altcanton-view/src/pipeline.rs:33`, `:221`
- Test: `crates/altcanton-store/tests/integration.rs`, `crates/altcanton-view/tests/pipeline.rs`, `crates/altcanton-view/tests/e2e_multi_participant.rs`

**Interfaces:**
- Consumes: Task 1's `CodeRef`; Task 2's codec, through `altcanton-view`'s dev-dependency on `altcanton-proto`.
- Produces: `Created` nodes with `template_module` and `template_name`; `ContractRow::code_ref: CodeRef`. Task 5 consumes `ContractRow` through `altcanton-execution::neo4j`. `RESERVED_CREATED` is `pub(crate)`: only `commit.rs` and `reads.rs` use it, and the view keeps its own list, so nothing outside the crate needs the path.

**Exit criterion:** `cargo test -p altcanton-store -p altcanton-view -- --test-threads=1` passes. Docker must run. These two suites take about 110 seconds each.

- [ ] **Step 0: Sweep the construction sites, so the tests can compile at all**

Neither test file compiles after Task 1 until these move to `CodeRef::new`. Do this before writing a new assertion, or you cannot tell a real failure from a stale one.

- `crates/altcanton-store/tests/integration.rs`, twelve sites: lines 65, 81, 105, 130, 150, 186, 194, 234, 250, 273, 286, 299.
- `crates/altcanton-view/tests/pipeline.rs`, four sites: lines 27, 126, 238, 266.
- `crates/altcanton-view/tests/e2e_multi_participant.rs`, two sites: lines 90 and 104.

Two existing assertions compare `ContractRow::code_ref` against a `&str` and must change type, because §5.3 makes that field a `CodeRef`:

- `integration.rs:89` — `assert_eq!(row.code_ref, "m#T")` becomes `assert_eq!(row.code_ref, CodeRef::new("m", "T"))`. The spec requires this one by name: it is how `resolve_contract_returns_code_ref_and_arguments` asserts the typed value.
- `integration.rs:240` — `assert_eq!(row.code_ref, "m#Iou")` becomes `assert_eq!(row.code_ref, CodeRef::new("m", "Iou"))`.

`integration.rs` imports `altcanton_validation::{ContractStatus, LedgerStore}` today. The new test in Step 1 needs `StoreError` as well, and `Neo4jStore::graph` is a public **field**, not a method: existing call sites write `store.graph` and `store.inner.graph`. `neo4rs::query` is not imported in either file; both spell it in full.

- [ ] **Step 1: Write the failing store tests**

Extend `created_node_has_native_typed_properties` (`integration.rs:245`). It is the **directional** test for the pair, because its Cypher reads the properties by name. Its create uses `CodeRef::new("m", "Iou")`, so add two columns and two assertions:

```rust
    // Directional: a symmetric write/read swap would pass a round trip. Reading
    // by name is what pins which property holds which half. See spec §9.1.
    assert_eq!(row.get::<String>("module").unwrap(), "m");
    assert_eq!(row.get::<String>("name").unwrap(), "Iou");
```

Add the third `resolve_contract` path. The happy path and `Ok(None)` are already covered by `resolve_contract_returns_code_ref_and_arguments` (`integration.rs:77-97`).

```rust
/// A node written before the two-property split has no `template_module`.
/// neo4rs deserializes a null column into unit, and `String` rejects it, so the
/// read is loud rather than yielding an empty module. See spec §8.3.
#[tokio::test]
async fn resolve_contract_rejects_a_node_with_no_template_module() {
    let (_c, store) = start().await;
    store.bootstrap().await.unwrap();
    store.graph.run(neo4rs::query(
        "CREATE (c:Created {contract_id:'old-shape', template_name:'m#T', offset:0})"
    )).await.unwrap();
    let err = store.resolve_contract(&ContractId("old-shape".into())).await;
    assert!(matches!(err, Err(StoreError::Backend(_))), "got {err:?}");
}
```

Add a second, **independent** case to `create_payload_field_colliding_with_reserved_name_is_rejected` (`integration.rs:268`). It commits one transaction today whose create carries `arguments: json!({"offset": 7})` and asserts the commit fails. Add a second transaction, with its own `contract_id`, whose create carries `arguments: serde_json::json!({"template_module": 7})` and nothing else, and its own `assert!(store.commit(&tx2).await.is_err())`.

It must be a separate payload. One payload holding both keys rejects on `offset` and proves nothing about `template_module` — delete the new entry from `RESERVED_CREATED` and such a test stays green. Leave `create_payload_field_colliding_with_transient_name_is_rejected` (`:281`) alone.

Leave `reads_active_and_archived_and_unknown` (`integration.rs:31`) alone as well. It seeds `Created` nodes by raw Cypher with no `template_module` (lines 36 and 40) and stays green, because `contract_info_async` reads neither property. Do not "fix" those seeds.

- [ ] **Step 2: Write the failing view tests**

`stored_contract_reads_back_with_its_payload_intact` (fn at `crates/altcanton-view/tests/pipeline.rs:171`) is the only test that reads a stored contract back. Its assertion at line 178 becomes typed, and it gains a raw-Cypher read so the check is directional:

```rust
    assert_eq!(row.code_ref, CodeRef::new("m", "T"));
    // The view writes the node and the store reads it. This is the only
    // cross-crate check that both properties agree. See spec §12 item 1.
    let mut r = store.inner.graph.execute(neo4rs::query(
        "MATCH (c:Created {contract_id:'c0'}) \
         RETURN c.template_module AS module, c.template_name AS name"
    )).await.unwrap();
    let props = r.next().await.unwrap().unwrap();
    assert_eq!(props.get::<String>("module").unwrap(), "m");
    assert_eq!(props.get::<String>("name").unwrap(), "T");
```

Add `"template_module"` to the key list at `crates/altcanton-view/tests/pipeline.rs:282`, inside `payload_field_colliding_with_a_structural_property_is_rejected` (fn at `:279`). Without it a typo in `RESERVED` is caught by nothing.

- [ ] **Step 3: Share the reserved list and write two properties in the store**

In `commit.rs`, add the const near the top and rewrite the prose comment that enumerates the same strings (`commit.rs:135-140`). `reads.rs:87` carries a shorter comment on the same subject and is rewritten with it.

```rust
/// Structural properties on a committed `Created` node. A top-level payload
/// field with one of these names would overwrite one, so the commit rejects it.
/// `tmp_offset`/`tmp_idx` are still on the node at write time and are stripped
/// later, so an overwrite there would break the edge and party MATCHes.
///
/// The read path skips the same names (`reads.rs`), and `altcanton-view` keeps
/// its own superset for the nodes it writes. The binding invariant is that this
/// list covers every writer of a `Created` node.
pub(crate) const RESERVED_CREATED: &[&str] =
    &["contract_id", "template_module", "template_name", "offset", "tmp_offset", "tmp_idx"];
```

Write both properties at `commit.rs:128`:

```rust
                "CREATE (n:Created {contract_id:$cid, template_module:$module, template_name:$name, \
                 offset:$tmp_offset, tmp_offset:$tmp_offset, tmp_idx:$tmp_idx})"
            ).param("cid", cid.clone())
             .param("module", c.code_ref.module.clone())
             .param("name", c.code_ref.name.clone())))
```

Replace the `matches!` at `commit.rs:142` with `RESERVED_CREATED.contains(&k.as_str())`.

- [ ] **Step 4: Read two columns in the store**

At `reads.rs:69`, replace the `RETURN` clause. The `code_ref` alias disappears.

```cypher
RETURN c.template_module AS module, c.template_name AS name, properties(c) AS props,
       NOT EXISTS { (c)<-[:CONSUMES]-() } AS active,
       collect(DISTINCT s.party_id) AS sigs, collect(DISTINCT o.party_id) AS obs
```

Replace `row.get::<String>("code_ref")` at `reads.rs:78` with two typed reads and a `CodeRef::new`. Two columns rather than two lookups in the `props` map, so an absent property is loud; neo4rs errors on a null column, per the note at the top of this plan.

Replace the `matches!` at `reads.rs:88` with `RESERVED_CREATED.contains(&k.as_str())`, and update the comment at `reads.rs:87`. Change `ContractRow::code_ref` (`reads.rs:119`) to `CodeRef`.

- [ ] **Step 5: Write two properties in the view**

Add `"template_module"` to `RESERVED` (declared at `pipeline.rs:32`, its strings on line 33) and write both properties at `pipeline.rs:221`, the same shape as Step 3.

`RESERVED` feeds two call sites: `check_payloads` (`pipeline.rs:93`) and `write_props` (`pipeline.rs:334`). Only the first is reachable. `check_payloads` screens a create's keys with the same empty prefix and an exercise's with the same `arg.` prefix, before `write_props` runs, and `RESERVED` holds no `arg.`-prefixed string, so no action reaches the second check. Leave it in place as defence for a future path that writes properties without screening them, and expect no test to cover it. The spec records that accept in §5.4.

- [ ] **Step 6: Verify**

`cargo test -p altcanton-store -p altcanton-view -- --test-threads=1 2>&1 | rg "^test result|FAILED|panicked" | tail -20`. Paste every `test result` line. Docker must run.

---

## Task 4: The mechanical sweep

Four crates only construct and carry a `CodeRef`. None of them splits one, so every edit moves a construction to `CodeRef::new`. `altcanton-testkit`'s library is a dependency of `altcanton-validation`'s tests and `altcanton-execution`'s tests, so it has to land before Task 5.

**Files:**
- Modify: `crates/altcanton-testkit/src/lib.rs` (3)
- Modify: `crates/altcanton-validation/src/authorization.rs` (3), `src/consistency.rs` (2), `src/projection.rs` (6), `tests/partial_view.rs` (2)
- Modify: `crates/altcanton-ledger/examples/demo.rs` (2), `tests/end_to_end.rs` (2), `tests/success_criteria.rs` (4)

**Interfaces:** consumes Task 1's `CodeRef`. Produces nothing new.

**Exit criterion:** `cargo test -p altcanton-testkit -p altcanton-validation -p altcanton-ledger -- --test-threads=1` passes. Some of these suites need Docker.

- [ ] **Step 1: Move every construction**

`CodeRef("m#T".into())` becomes `CodeRef::new("m", "T")`. Do not change any assertion. If a change here needs more than a construction edit, stop: it means the spec missed a behaviour and the plan needs correcting before you continue.

- [ ] **Step 2: Verify**

`cargo test -p altcanton-testkit -p altcanton-validation -p altcanton-ledger -- --test-threads=1 2>&1 | rg "^test result|FAILED" | tail -20`. Paste every `test result` line.

---

## Task 5: The WIT record and the host

This is the task the spec's §12 item 1 warns about. The moment `contract.wit` changes, `bindgen!` regenerates in `altcanton-execution`, and `host.rs`, `interp.rs` and `tests/toolchain.rs` all break in the same edit. The checked-in `.wasm` fixtures were built against the old ABI, so after this task every integration test that loads a fixture fails **at instantiation**, not at compile time. That red is expected and Task 7 clears it. Do not chase it.

**Files:**
- Modify: `crates/altcanton-execution/wit/contract.wit`
- Modify: `crates/altcanton-execution/src/wire.rs`, `src/interp.rs`, `src/host.rs`, `src/neo4j.rs`, `src/reader.rs`, `src/builder.rs`
- Modify: `crates/altcanton-execution/tests/*.rs`, `crates/altcanton-execution/examples/demo.rs`
- Test: `crates/altcanton-execution/src/wire.rs` (its `mod tests`)

**Interfaces:**
- Consumes: Task 1's `CodeRef`; Task 3's `ContractRow`.
- Produces: the WIT world with `record code-ref`; `wire::to_wit` and `wire::from_wit`; six changed public signatures in `interp.rs`; `Command::Create { code_ref: CodeRef, .. }`; `InMemoryContracts::insert` taking a `CodeRef`. Tasks 6 and 7 consume the ABI.

**Exit criterion:** `cargo check -p altcanton-execution --all-targets` passes with no new warnings. `cargo test -p altcanton-execution --lib` passes. Every fixture-loading integration test fails at instantiation; name them in the report.

- [ ] **Step 1: Write the failing `wire` tests, and delete the one that goes**

Delete `wire::tests::code_ref_split` (`wire.rs:21-25`, including its `#[test]` on line 21). It tests `split_code_ref`, which this task removes, and it is the visible end of the `("solo", "solo")` fallback the spec's §2.3 describes.

```rust
    #[test]
    fn wit_conversions_keep_each_field_in_place() {
        // Field identity, not a round trip: both fields are String, so a swap
        // in both directions round-trips cleanly. See spec §9.1.
        let w = to_wit(&CodeRef::new("counter", "Counter"));
        assert_eq!(w.module, "counter");
        assert_eq!(w.name, "Counter");
        let back = from_wit(crate::host::ledger::CodeRef {
            module: "iou".into(), name: "Iou".into(),
        });
        assert_eq!(back, CodeRef::new("iou", "Iou"));
    }
```

- [ ] **Step 2: Change the WIT**

```wit
package alt:contract@0.1.0;

interface ledger {
  /// Names one template: the package that defines it, and its name in that package.
  record code-ref {
    module: string,
    name: string,
  }

  create: func(code: code-ref, args: list<u8>) -> string;
  fetch: func(cid: string) -> result<list<u8>, string>;
  exercise: func(cid: string, choice: string, arg: list<u8>) -> result<list<u8>, string>;
  log: func(msg: string);
}

world contract {
  use ledger.{code-ref};
  import ledger;
  export exercise-choice: func(code: code-ref, contract-arg: list<u8>, choice: string, choice-arg: list<u8>) -> result<list<u8>, string>;
  export signatories: func(code: code-ref, contract-arg: list<u8>) -> list<string>;
  export observers: func(code: code-ref, contract-arg: list<u8>) -> list<string>;
  export controllers: func(code: code-ref, contract-arg: list<u8>, choice: string, choice-arg: list<u8>) -> list<string>;
  export choice-observers: func(code: code-ref, contract-arg: list<u8>, choice: string, choice-arg: list<u8>) -> list<string>;
  export consuming: func(code: code-ref, choice: string) -> bool;
  export precond: func(code: code-ref, contract-arg: list<u8>) -> result<_, string>;
}
```

`import ledger;` stays. `use` brings in the type, not the interface's functions, so without the import no guest gets `create`/`fetch`/`exercise`/`log`.

- [ ] **Step 3: Replace the parse with two conversions**

In `wire.rs`, delete `split_code_ref` and add the two conversions. The file imports only `altcanton_model::ContractId` today, so add `CodeRef` to that import.

```rust
/// The model type crossing to the WIT record, for an export call.
pub fn to_wit(c: &CodeRef) -> crate::host::ledger::CodeRef {
    crate::host::ledger::CodeRef { module: c.module.clone(), name: c.name.clone() }
}

/// The WIT record crossing back, for the `create` import.
pub fn from_wit(c: crate::host::ledger::CodeRef) -> CodeRef {
    CodeRef { module: c.module, name: c.name }
}
```

Named functions rather than `From` impls: `tests/toolchain.rs` has its own `bindgen!` and therefore its own, distinct WIT type, so it cannot use these.

- [ ] **Step 4: Change the six signatures in `interp.rs`**

`party_list_export` (`:37`), `required_parties` (`:59`), `consuming_of` (`:68`), `precond` (`:76`), `do_create` (`:107`) and `run_choice_body` (`:152`) all take `code_ref: &CodeRef`.

Four of the six call `component()` and one export: `party_list_export`, `consuming_of`, `precond` and `run_choice_body`. In each, replace `let (module, template) = split_code_ref(code_ref);` with `&code_ref.module` at the `component()` call and `&to_wit(code_ref)` at the export call.

The other two call neither, so do not go looking. `required_parties` splits at `:62` only to build its rejection message, and `do_create` delegates to the other three and then re-wraps. Their edits are the ones named just below.

`required_parties`'s message becomes `format!("{which:?} on {code_ref} returned no parties")`, using `Display`.

Two more conversions disappear and neither is a parse: `interp.rs:113`'s `record_create(CodeRef(code_ref.to_string()), ..)` becomes `code_ref.clone()`, and `interp.rs:132`'s `let code_ref = r.code_ref.0.clone();` becomes `r.code_ref.clone()`.

`Command::Create` carries a `CodeRef`. `run_create_command` (`interp.rs:215`) takes `&CodeRef`. `reinterpret` clones the typed value instead of cloning `c.code_ref.0`.

- [ ] **Step 5: Change `host.rs`, `neo4j.rs` and `reader.rs`**

`host.rs`'s `create` import receives `ledger::CodeRef` and calls `from_wit` once. `neo4j.rs:23`'s `CodeRef(r.code_ref)` becomes `r.code_ref`, because `ContractRow` is already typed. `InMemoryContracts::insert` (`reader.rs:29`) takes an owned `CodeRef`.

- [ ] **Step 6: Move every call site**

`InMemoryContracts::insert` has 17 call sites and `run_create_command` has 14. `src/builder.rs` holds five test constructions (lines 71, 83, 100, 107, 115), `src/reader.rs:69` one, and `src/reader.rs:32`'s own construction goes away with the signature.

Named sites, so nothing is hunted twice:

- `examples/demo.rs` calls `run_create_command` at lines 58, 87 and 96.
- `tests/metadata.rs` (lines 28, 30, 31, 38) and `tests/purity.rs:23` call the changed public functions directly.
- `tests/conformance.rs` holds two `CodeRef(..)` constructions (`:127`, `:145`) and four `Command::Create { code_ref: "counter#Counter".into() }` (`:22`, `:23`, `:88`, `:89`). `Command::Create::code_ref` is now a `CodeRef` with no `From<&str>`, so every `.into()` there breaks. `conformance` is the suite Task 8 calls load-bearing, so do not leave it for last.
- `tests/e2e.rs`, `tests/conformance_commit.rs`, `tests/branching.rs`, `tests/validation.rs`, `tests/nesting.rs`, `tests/determinism.rs` and `tests/error_kinds.rs` each hold `insert` or `run_create_command` call sites. Let the compiler enumerate them; the counts above are the total to expect.

Two existing assertions become typed:

- `tests/disclosure.rs:97` — `assert_eq!(child.code_ref, CodeRef::new("disclosure", "Revealed"))`. This is the only end-to-end `from_wit` path: the value came from the guest calling `ledger::create` inside a choice body.
- `tests/neo4j_reader.rs:41` — `assert_eq!(resolved.code_ref, CodeRef::new("m", "Iou"))`. This is the only test of the store-to-execution reader path.

`tests/purity.rs:23` keeps module `"probes"` and name `"Naughty"`. The trap under test must fire on the import from a pure export, before any registry lookup, so a foreign module here would change what the test measures.

- [ ] **Step 7: Change `tests/toolchain.rs`**

It keeps its own `bindgen!` — reusing the host crate's generated types is out of scope, and the spec's §12 item 2 leaves the decision here. One of its four `Host` methods changes: `create` takes `ledger::CodeRef`. `fetch` and `exercise` take a contract id and `log` a message, so all three keep their `String`. Its three `call_*` sites (lines 43, 44, 46) build the record inline, against this file's own type.

Keep the `call_consuming(.., "Nope") == false` assertion. It is the only place in the suite that pins a silent fall-through on the real compiled component.

- [ ] **Step 8: Verify, and name the expected red**

`cargo check -p altcanton-execution --all-targets 2>&1 | tail -20` must pass. The only new warnings this task may produce are `dead_code` on `to_wit` or `from_wit` if a call site was missed; treat one as a missed site rather than as noise. `cargo test -p altcanton-execution --lib 2>&1 | tail -5` must pass.

Then run one fixture-loading test to confirm the failure mode is instantiation and not something else: `cargo test -p altcanton-execution --test toolchain 2>&1 | tail -20`. Paste the error. Report the list of integration tests now failing, so Task 7 can compare against it.

---

## Task 6: The Layer 3 participant

**Files:**
- Modify: `crates/altcanton-participant/tests/apply_loop.rs` (1 construction)
- Modify: `crates/altcanton-participant/examples/demo_layer3.rs` (5 sites)

**Interfaces:** consumes Tasks 1, 2, 3 and 5. Produces nothing new.

**Exit criterion:** `cargo check --workspace --all-targets` passes with no new warnings. The whole workspace compiles again for the first time since Task 1.

- [ ] **Step 1: Change the five demo sites**

- `struct Authored`'s `code_ref: String` (line 65) becomes a `CodeRef`;
- `record()`'s `code_ref: c.code_ref.0.clone()` (line 107) becomes `c.code_ref.clone()`;
- `reader.insert(&c.id, &c.code_ref, ..)` (line 93) passes the typed value, cloned, because `insert` takes it by value;
- the two `Command::Create { code_ref: "disclosure#Shared".into() }` (lines 124 and 135) become `CodeRef::new("disclosure", "Shared")` and `CodeRef::new("disclosure", "Private")`;
- the browser grass style `caption: "{template_name}"` (line 239) and the guide's embedded Cypher (line 296) both gain the module. The caption keeps saying which package a node came from; the query returns `c.template_module` as its own column. Keep the embedded query in step with the Layer 3 query in `docs/demo-cypher.md`, which Task 8 edits.

`println!("… {} …", row.code_ref)` at line 425 does **not** change. `Display` keeps it printing `disclosure#Shared`, and it is the concrete instance of the spec's §8.4.

- [ ] **Step 2: Verify**

`cargo check --workspace --all-targets 2>&1 | rg "^(error|warning)" | head -20`. Expected: no errors, and no warnings beyond the pre-existing ones in `altcanton-view`, `altcanton-ledger` and the `altcanton-execution` tests.

---

## Task 7: `altcanton-contract` — the traits, the guards and the macro

**Files:**
- Modify: `crates/altcanton-contract/src/lib.rs`
- Modify: `crates/altcanton-contract/src/guest.rs`
- Modify: `crates/altcanton-contract/src/bindings.rs`
- Test: `crates/altcanton-contract/src/guest.rs`'s `mod tests`, and `lib.rs`'s

**Interfaces:**
- Consumes: the WIT world of Task 5, through the hand-written stand-in, which must mirror it.
- Produces: `Template::MODULE`, `Template::NAME`, `Ledger::create(module, name, args)`, `str_eq`, `count_pair`, `count_triple`, `Listed`, and a `guest!` whose expansion is seven `match` expressions plus four `const`-evaluated guards. Task 8 consumes them.

**Exit criterion:** `cargo test -p altcanton-contract` passes, and `cargo clippy -p altcanton-contract --all-targets` adds no warnings.

The stand-in and the macro must change in the same edit, or this crate's own test module does not compile. Do not try to split them.

- [ ] **Step 1: Update the stand-in for the generated bindings**

`bindings.rs` mirrors `wit/contract.wit`. wit-bindgen puts `pub type CodeRef = alt::contract::ledger::CodeRef;` at the bindings root, so the stand-in must expose the type at the root too — the macro names it `crate::bindings::CodeRef`.

```rust
//! See the module comment in `lib.rs`. Signatures mirror `wit/contract.wit`.
#![allow(dead_code)]

pub type CodeRef = alt::contract::ledger::CodeRef;

pub trait Guest {
    fn exercise_choice(code: CodeRef, ca: Vec<u8>, c: String, a: Vec<u8>) -> Result<Vec<u8>, String>;
    fn signatories(code: CodeRef, ca: Vec<u8>) -> Vec<String>;
    fn observers(code: CodeRef, ca: Vec<u8>) -> Vec<String>;
    fn controllers(code: CodeRef, ca: Vec<u8>, c: String, a: Vec<u8>) -> Vec<String>;
    fn choice_observers(code: CodeRef, ca: Vec<u8>, c: String, a: Vec<u8>) -> Vec<String>;
    fn consuming(code: CodeRef, c: String) -> bool;
    fn precond(code: CodeRef, ca: Vec<u8>) -> Result<(), String>;
}

pub mod alt { pub mod contract { pub mod ledger {
    #[derive(Clone, Debug, PartialEq)]
    pub struct CodeRef { pub module: String, pub name: String }
    pub fn create(_code: &CodeRef, _args: &[u8]) -> String { "cid:0".to_string() }
    pub fn fetch(_cid: &str) -> Result<Vec<u8>, String> { Err("no fetch".into()) }
    pub fn exercise(_cid: &str, _c: &str, _a: &[u8]) -> Result<Vec<u8>, String> { Err("no exercise".into()) }
    pub fn log(_msg: &str) {}
}}}

macro_rules! __stub_export { ($($t:tt)*) => {}; }
pub(crate) use __stub_export as export;
```

A green `cargo test -p altcanton-contract` does not prove the macro compiles in a guest. This stand-in can drift from wit-bindgen's output, and only `just build-contracts` in Task 8 catches that.

- [ ] **Step 2: Change the traits and the helpers in `lib.rs`**

`Template` declares `MODULE` and `NAME`; `fn name()` is deleted. `Ledger::create` takes `module: &str, name: &str, args: &[u8]`. Two adjacent `&str` are acceptable here because this trait has one caller: `create<T>` at `lib.rs:42` passes `T::MODULE, T::NAME`, and every guest calls `ac::create(l, &tpl)`.

```rust
pub trait Template: Serialize + DeserializeOwned {
    /// The package that defines this template.
    const MODULE: &'static str;
    /// Its name inside that package.
    const NAME: &'static str;
    fn signatories(&self) -> Vec<Party>;
    fn observers(&self) -> Vec<Party> { Vec::new() }
    fn precond(&self) -> Result<(), String> { Ok(()) }
}
```

```rust
pub fn create<T: Template>(l: &dyn Ledger, tpl: &T) -> String {
    l.create(T::MODULE, T::NAME, &encode(tpl))
}
```

Export the two new items and drop `same_module`:

```rust
mod guest;
pub use guest::{str_eq, Listed};
```

Update the `MockLedger` in `lib.rs`'s tests (`lib.rs:81`) to record the module and the name. Flatten the record to a 3-tuple rather than nesting a pair:

```rust
#[derive(Default)] struct MockLedger { created: RefCell<Vec<(String, String, Vec<u8>)>> }
```

`RefCell<Vec<((String, String), Vec<u8>)>>` is the obvious shape and it trips `clippy::type_complexity`, which would break this task's own exit criterion. Measured: the flat 3-tuple is silent.

`create` pushes `(module.into(), name.into(), args.to_vec())`. `author_choice_runs_against_mock_ledger`'s assertion at `lib.rs:99` becomes `assert_eq!((&created[0].0[..], &created[0].1[..]), ("sample", "Sample"))`, and its payload read moves from `created[0].1` to `created[0].2`. The `Sample` fixture at `lib.rs:68` declares `MODULE = "sample"` and `NAME = "Sample"`.

- [ ] **Step 3: Replace `same_module` with `str_eq` and `Listed`**

In `guest.rs`, delete `same_module` and its test `same_module_separates_packages` (`guest.rs:318-325`, including its `#[test]` on line 318), and add the four items the guards need.

```rust
/// Byte equality, usable in a `const` assertion. `str::eq` is not const on this
/// toolchain, which is why this exists.
pub const fn str_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() { return false; }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] { return false; }
        i += 1;
    }
    true
}

/// How many entries of `listed` hold this template key. The dispatch key is
/// unique when the answer is one.
pub const fn count_pair(listed: &[(&str, &str)], module: &str, name: &str) -> usize {
    let mut count = 0;
    let mut i = 0;
    while i < listed.len() {
        if str_eq(listed[i].0, module) && str_eq(listed[i].1, name) { count += 1; }
        i += 1;
    }
    count
}

/// The same, for a choice key.
pub const fn count_triple(
    listed: &[(&str, &str, &str)], module: &str, name: &str, choice: &str,
) -> usize {
    let mut count = 0;
    let mut i = 0;
    while i < listed.len() {
        if str_eq(listed[i].0, module) && str_eq(listed[i].1, name) && str_eq(listed[i].2, choice) {
            count += 1;
        }
        i += 1;
    }
    count
}

/// Marks a template as listed in a `guest!` invocation's `templates:` list. The
/// macro implements it for every listed template and then asserts the bound for
/// every listed choice's `Choice::Tpl`. That is what makes the list type-level:
/// a string comparison would let two different Rust types with the same MODULE
/// and NAME satisfy each other, and then one export would answer as one type
/// while another answered as the other. Never implement this by hand.
pub trait Listed {}
```

```rust
#[test]
fn str_eq_separates_a_prefix_collision() {
    assert!(super::str_eq("counter", "counter"));
    assert!(!super::str_eq("counter", "count"));
    assert!(!super::str_eq("count", "counter"));
    assert!(!super::str_eq("demo", "demo2"));
}

#[test]
fn count_pair_and_count_triple_distinguish_absent_unique_and_duplicated() {
    let tpls = [("m", "T"), ("m", "U"), ("m", "T")];
    assert_eq!(super::count_pair(&tpls, "m", "U"), 1);
    assert_eq!(super::count_pair(&tpls, "m", "T"), 2);
    assert_eq!(super::count_pair(&tpls, "m", "Nope"), 0);
    let chs = [("m", "T", "Go"), ("m", "T", "Go"), ("m", "U", "Go")];
    assert_eq!(super::count_triple(&chs, "m", "U", "Go"), 1);
    assert_eq!(super::count_triple(&chs, "m", "T", "Go"), 2);
    assert_eq!(super::count_triple(&chs, "m", "T", "Stop"), 0);
}
```

Those three answers — zero, one, more than one — are what the guard's `== 1` assertion distinguishes.

- [ ] **Step 4: Rewrite the macro's expansion**

Rewrite the rustdoc first — the module comment on lines 1-6 describes a template name arriving as a string, and lines 32-37 describe the union and the deleted module guard. Both are now wrong.

Keep both `compile_error!` arms and the invocation form. The third arm's expansion gains four guards:

```rust
        impl $crate::Listed for $first {}
        $(impl $crate::Listed for $tpl {})*

        const _: () = {
            const TPL_KEYS: &[(&str, &str)] = &[
                (<$first as $crate::Template>::MODULE, <$first as $crate::Template>::NAME),
                $((<$tpl as $crate::Template>::MODULE, <$tpl as $crate::Template>::NAME),)*
            ];
            const CHOICE_KEYS: &[(&str, &str, &str)] = &[
                $((<<$ch as $crate::Choice>::Tpl as $crate::Template>::MODULE,
                   <<$ch as $crate::Choice>::Tpl as $crate::Template>::NAME,
                   <$ch as $crate::Choice>::NAME),)*
            ];

            // 1. every listed template belongs to this package's module.
            $(assert!(
                $crate::str_eq(
                    <$tpl as $crate::Template>::MODULE,
                    <$first as $crate::Template>::MODULE,
                ),
                concat!("guest!: ", stringify!($tpl), " declares a different MODULE from the first listed template")
            );)*

            // 2. no two listed templates share a dispatch key. A const-eval
            //    panic is a hard error, so this crosses the crate boundary --
            //    unlike `unreachable_patterns`, which rustc suppresses for a
            //    foreign macro's expansion. See the spec, §7.5.
            assert!(
                $crate::count_pair(TPL_KEYS,
                    <$first as $crate::Template>::MODULE,
                    <$first as $crate::Template>::NAME) == 1,
                concat!("guest!: ", stringify!($first),
                        " shares its MODULE and NAME with another listed template")
            );
            $(assert!(
                $crate::count_pair(TPL_KEYS,
                    <$tpl as $crate::Template>::MODULE,
                    <$tpl as $crate::Template>::NAME) == 1,
                concat!("guest!: ", stringify!($tpl),
                        " shares its MODULE and NAME with another listed template")
            );)*

            // 3. no two listed choices share a dispatch key.
            $(assert!(
                $crate::count_triple(CHOICE_KEYS,
                    <<$ch as $crate::Choice>::Tpl as $crate::Template>::MODULE,
                    <<$ch as $crate::Choice>::Tpl as $crate::Template>::NAME,
                    <$ch as $crate::Choice>::NAME) == 1,
                concat!("guest!: ", stringify!($ch),
                        " shares its template and NAME with another listed choice")
            );)*

            // 4. every listed choice's template is itself listed, by type
            //    identity rather than by name.
            const fn listed<T: $crate::Listed>() {}
            $(listed::<<$ch as $crate::Choice>::Tpl>();)*
        };
```

Every repetition is flat. `macro_rules!` cannot repeat `$tpl` inside a `$ch` repetition, because both bind at depth one — the diagnostic is `error: meta-variable 'ch' repeats 1 time, but 'tpl' repeats 0 times` for a one-template guest. Building the two key slices from one flat repetition each is what avoids the nesting.

With `choices: []`, `CHOICE_KEYS` is an empty slice and no assertion references it. Measured: that compiles clean from a foreign macro, with no dead-code diagnostic. No test in `altcanton-contract` can reach the empty-`choices:` expansion, because a second `guest!` in this crate would declare a second `HostLedger` and `Component` and call `export!` twice. The spec accepts that at §6.4, and calls the accept forced rather than chosen.

Each per-choice export becomes one `match` over a triple. No `#[deny(unreachable_patterns)]`: it would be inert, and guard 2 and guard 3 above do the work.

```rust
            fn consuming(code: crate::bindings::CodeRef, c: String) -> bool {
                match (code.module.as_str(), code.name.as_str(), c.as_str()) {
                    $((<<$ch as $crate::Choice>::Tpl as $crate::Template>::MODULE,
                       <<$ch as $crate::Choice>::Tpl as $crate::Template>::NAME,
                       <$ch as $crate::Choice>::NAME)
                        => $crate::choice_consuming::<$ch>(),)*
                    _ => false,
                }
            }
```

Each per-template export becomes one `match` over a pair, from `$first` plus the `$tpl` repetition **only**. The union with each choice's `Choice::Tpl` is gone: it would produce a duplicate arm for every guest, `macro_rules!` cannot deduplicate types, and guard 4 makes it redundant — a choice's template is always listed, so the `$tpl` arms already cover it. Inside `altcanton-contract`'s own test module the invocation is same-crate, so a duplicate arm there also warns and the crate would not build clean.

```rust
            fn signatories(code: crate::bindings::CodeRef, ca: Vec<u8>) -> Vec<String> {
                match (code.module.as_str(), code.name.as_str()) {
                    (<$first as $crate::Template>::MODULE, <$first as $crate::Template>::NAME)
                        => $crate::tpl_signatories::<$first>(&ca),
                    $((<$tpl as $crate::Template>::MODULE, <$tpl as $crate::Template>::NAME)
                        => $crate::tpl_signatories::<$tpl>(&ca),)*
                    _ => Vec::new(),
                }
            }
```

The two loud fall-throughs name both parts:

```rust
                    _ => Err(format!("unknown template {}#{}", code.module, code.name)),
                    _ => Err(format!("no choice {c} on {}#{}", code.module, code.name)),
```

The generated `HostLedger::create` builds the record:

```rust
            fn create(&self, module: &str, name: &str, args: &[u8]) -> String {
                crate::bindings::alt::contract::ledger::create(
                    &crate::bindings::CodeRef { module: module.to_string(), name: name.to_string() },
                    args,
                )
            }
```

Preserve the token-identity property the handover names. Each per-choice match expands from one `$ch` repetition with byte-identical arm patterns; each per-template match from `$first` plus one `$tpl` repetition. The `Listed` impls are a fourth copy of the same enumeration, and divergence there fails safe — a missing impl is a compile error, never a silent miss.

- [ ] **Step 5: Move the macro's tests, and keep the `Ping` one**

The fixtures declare `MODULE`/`NAME` instead of `CODE_REF`: `Counter`, `Note` and `Ping` all in module `"demo"`.

`Ping` **joins** the `templates:` list. `Tick::Tpl` is `Ping`, so Step 4's `Listed` bound rejects the invocation otherwise:

```rust
    crate::guest! {
        templates: [Counter, Note, Ping],
        choices:   [Bump, Tick],
    }
```

Rename `a_template_known_only_through_a_choices_tpl_still_gets_its_rows` to
`a_choices_template_is_listed_and_answers` and keep all three assertions. They are now the positive
evidence for the `Listed` guard, and they are the only coverage of `Ping::observers` and
`Ping::precond`.

Every call becomes a record. Keep `the_five_channelless_exports_stay_silent_for_now` and both loud
tests — `an_unknown_template_is_rejected_by_precond_and_named` (`guest.rs:288-291`) and
`an_unknown_choice_is_rejected_by_exercise_choice_and_named` (`:294-298`). Their assertions survive the
new messages unchanged, so each is a signature edit only.

Add the five miss cases. One per export family and dimension rather than per export: §6.2's token
identity means a miss that reaches the wildcard in one export reaches it in the others.

```rust
    fn demo(name: &str) -> crate::bindings::CodeRef {
        crate::bindings::CodeRef { module: "demo".into(), name: name.into() }
    }
    fn foreign(name: &str) -> crate::bindings::CodeRef {
        crate::bindings::CodeRef { module: "other".into(), name: name.into() }
    }

    /// The module is part of the dispatch key now, so a matching name under
    /// another module must not answer. This case owns the assertion that the
    /// message names both parts.
    #[test]
    fn a_foreign_module_is_rejected_by_precond_and_both_parts_are_named() {
        let err = Component::precond(foreign("Counter"), counter_args()).unwrap_err();
        assert!(err.contains("other"), "message should name the module, got: {err}");
        assert!(err.contains("Counter"), "message should name the template, got: {err}");
    }

    #[test]
    fn a_foreign_module_is_rejected_by_exercise_choice() {
        let (ca, a) = (counter_args(), encode(&Bump));
        assert!(Component::exercise_choice(foreign("Counter"), ca, "Bump".into(), a).is_err());
    }

    #[test]
    fn a_foreign_module_stays_silent_on_signatories() {
        assert_eq!(Component::signatories(foreign("Counter"), counter_args()), Vec::<String>::new());
    }

    #[test]
    fn a_foreign_module_stays_silent_on_consuming() {
        assert!(!Component::consuming(foreign("Counter"), "Bump".into()));
    }

    /// A known module with an unknown template name, on a per-choice export.
    /// Untested in any form before this change.
    #[test]
    fn an_unknown_template_stays_silent_on_controllers() {
        let (ca, a) = (counter_args(), encode(&Bump));
        assert_eq!(Component::controllers(demo("Nope"), ca, "Bump".into(), a), Vec::<String>::new());
    }
```

- [ ] **Step 6: Verify**

`cargo test -p altcanton-contract 2>&1 | tail -20` and `cargo clippy -p altcanton-contract --all-targets 2>&1 | rg "^warning|^error" | head`. Paste both. Never run `cargo clippy --fix` here.

---

## Task 8: The guests, the fixtures and the whole suite

**Files:**
- Modify: `example-contracts/counter/src/lib.rs`, `example-contracts/iou/src/lib.rs`, `example-contracts/disclosure/src/lib.rs`
- Modify: `adversarial-guests/probes/src/lib.rs`
- Regenerated: all four `src/bindings.rs`; all four `crates/altcanton-execution/tests/fixtures/*.wasm`

**Interfaces:** consumes Task 5's WIT and Task 7's traits and macro. Produces the fixtures the whole suite runs against.

**Exit criterion:** `cargo test --workspace -- --test-threads=1` passes, with a count to compare against the baseline of 191 passed / 0 failed / 1 ignored across 53 binaries.

- [ ] **Step 1: Convert the three macro guests**

Each `const CODE_REF: &'static str = "counter#Counter";` becomes two consts. `counter` has one template, `iou` one, `disclosure` three. No `guest!` invocation changes.

```rust
impl Template for Counter {
    const MODULE: &'static str = "counter";
    const NAME: &'static str = "Counter";
    ...
}
```

- [ ] **Step 2: Convert `probes` by hand**

It keeps its hand-written table on purpose, so four things change.

Its two `Template` impls carry `const CODE_REF` and must move to `MODULE`/`NAME` like the other guests: `Ticker` at `probes/src/lib.rs:11` and `Silent` at `:19`, both in module `"probes"`. Step 1 covers only the three macro guests, and without this `just build-contracts` fails on `probes`.

Every `match` arm key gains the module: `("Ticker", "Tick")` becomes `("probes", "Ticker", "Tick")`, and `"Silent"` becomes `("probes", "Silent")`. Its `HostLedger::create` (`probes/src/lib.rs:52`) builds the record itself. Its `Naughty` arm (`lib.rs:72`) passes a hand-built record:

```rust
            ("probes", "Naughty") => {
                let _ = imports::create(
                    &bindings::CodeRef { module: "probes".into(), name: "Naughty".into() }, &ca);
                vec!["alice".into()]
            }
```

`Naughty`'s module stays `"probes"`. `crates/altcanton-execution/tests/purity.rs:23` reaches it as module `probes`, and the trap under test must fire on the import from a pure export, before any registry lookup.

Leave `observers` returning an empty vector for every template. That is the deliberate omission `adversarial-guests/README.md:24` records. Leave `Mute` without a `controllers` arm, for the same reason.

- [ ] **Step 3: Rebuild all four fixtures**

`just build-contracts` from the repo root. It regenerates each guest's `src/bindings.rs` from the new WIT before compiling, so those four files change too. Expect all four `.wasm` files to change even though `probes` is the only guest whose dispatch table is hand-edited: `altcanton-contract` is a path dependency of every guest.

If a guest fails to compile, read the error against the stand-in in `crates/altcanton-contract/src/bindings.rs`. A mismatch there is the drift Task 7 Step 1 warns about, and the stand-in is what is wrong.

- [ ] **Step 4: Run the whole suite**

`cargo test --workspace -- --test-threads=1 2>&1 | rg "^test result|FAILED|panicked" | tail -40`

Docker must run. Paste every `test result` line and the totals.

The baseline is 191 passed, 0 failed, 1 ignored, 53 binaries — 192 test functions in all. This plan adds five model tests, four proto tests, two store tests, one wire test, two `altcanton-contract` guard tests and five `altcanton-contract` miss cases, and it deletes two tests, so **expect 205 listed: 204 passed, 0 failed, 1 ignored, 53 binaries**. State the arithmetic against what you actually measure, and explain any difference rather than restating the total.

`conformance` is the load-bearing suite here. It re-runs a transaction and compares byte for byte, including contract ids, which now hash two fields. So a green `conformance` is what proves the host, the guest, the macro and the id derivation all agree.

- [ ] **Step 5: Clippy**

`cargo clippy --all-targets 2>&1 | rg "^warning|^error" | head -30`. Flag only warnings that are new. Pre-existing ones live in `altcanton-view`, `altcanton-ledger` and the `altcanton-execution` tests.

---

## Task 9: The docs, the demo and the follow-up

**Files:**
- Modify: `docs/contract-language.md`, `docs/demo-cypher.md`, `CHANGELOG.md`, `HANDOVER.md`

**Exit criterion:** the Layer 3 demo runs and its graph shows both properties; one follow-up issue is filed; the pull request is open.

- [ ] **Step 0: The `justfile` recipe comment**

The spec's §12 item 3 asks where the warning about stale demo data lives. Decide it here: the `neo4j-layer3` recipe gains one comment line, because a reader who hits `StoreError::Backend` is looking at the recipe, not at the handover.

```
# Stop and restart these for a clean run: bootstrap() never clears data, and a
# Created node written before the template_module/template_name split fails to read.
```

The handover carries the same fact for the next session, so both readers are covered.

- [ ] **Step 1: `docs/contract-language.md`, six places**

- the `Template` block (lines 28-30) declares `MODULE` and `NAME` and drops `name()`;
- the `Ledger` block (line 62) and the `MockLedger` example (line 274) take two `&str`;
- the enforced reserved-name list (line 310) gains `template_module`;
- the empty-party-set rule (line 315) says the message names the code ref, not the template;
- Current limitations replaces the shadowing bullet (lines 353-357). The collision is now impossible
  inside a `guest!` invocation, because the module is part of the dispatch key and the template list is
  type-level. It stays possible in a hand-written table, which `adversarial-guests/` has on purpose. Say
  which is which. Keep the "One template per `code_ref`" bullet (line 352), reworded as the packaging
  convention it is;
- the "Keeping this current" checklist (line 370) names `same_module`; replace it with `str_eq` and
  `Listed`.

Also record the ABI change in the section "The boundary: a typed ABI carrying an opaque payload"
(`contract-language.md:188`). The ABI now carries a typed `code-ref` record, so the payload is the only
opaque thing left crossing it. That strengthens the boundary decision the document already states; it
does not reopen it, and it adds no payload read path.

- [ ] **Step 2: `docs/demo-cypher.md`, nine places**

Every query that filters on `template_name` (lines 80, 124, 237) now filters on the bare name, and the
prose that quotes such a filter (line 41) changes with them. Describe the second property (lines 14-17).
Add the module to the display queries (lines 73, 112, 119, 223). Keep the Layer 3 section's query in step
with the copy embedded in `crates/altcanton-participant/examples/demo_layer3.rs:296`.

- [ ] **Step 3: `CHANGELOG.md`**

One entry under `### Added` or `### Changed`, in the file's existing dense style. State what a reader
needs: `CodeRef` is two fields; contract ids change; the WIT ABI carries a record; the `Created` node
carries two properties; the generated table is a `match` under a type-level template list.

- [ ] **Step 4: File one follow-up issue**

The spec's §12 item 6. One issue covering three conceded gaps that share a cause — no mechanism keeps
two things in step, and no test notices:

- the four deletable guards of §8.1, with `trybuild` as the option the pilot decides. All four are
  `const`-evaluated or type-level, and none is covered by a test;
- §8.2's accepted empty module and name, until sub-project 3d;
- §5.9's duplicated Layer 3 query, in the doc and in the demo binary.

Use `gh issue create`. Reference the pull request.

- [ ] **Step 5: Run the Layer 3 demo**

The demo is the only consumer of two fixtures no test runs, and the only check on the caption string and
the guide's embedded query.

Restart the databases first, because `bootstrap()` never clears data and a stale `Created` node has no
`template_module`:

```
just neo4j-layer3-stop
just demo-layer3-up
```

Report what the graph shows: both properties on every `Created` node, the node captions, and the guide
query's columns. Then stop the demo with `just neo4j-layer3-stop`.

- [ ] **Step 6: Rewrite `HANDOVER.md`**

Correct the `cargo fmt` figure from 422 to 450 across 67 files. Record the measured test total, what this
change delivered, the two decisions flagged for the pilot at the merge gate (§8.1 and §8.2), the filed
issue, and the next piece of work, which is §14 item 1 — the error channel on five exports.

- [ ] **Step 7: Open the pull request**

Small, focused body: what changed, why, how it was tested, and the key decisions. Follow the plain-writing
rules. Name the two pilot decisions explicitly, so the merge gate is substantive.
