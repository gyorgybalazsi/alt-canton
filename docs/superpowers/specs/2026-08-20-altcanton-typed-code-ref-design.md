# alt-canton — A typed `CodeRef` (one string becomes two fields)

**Status:** In review (drafted 2026-08-20, revised 2026-08-21 after four review passes)
**Scope:** Sub-project 2 of the guest-dispatch work, items 2 and 3 of
`2026-08-20-altcanton-guest-dispatch-codegen-design.md` §14. `altcanton_model::CodeRef` becomes a
two-field struct. `Template` declares `MODULE` and `NAME`, and `Template::name()` dies. The WIT world
carries a `code-ref` record instead of a template-name string, so `split_code_ref` dies too. The proto
gains a message, and the `Created` node gains a second property. The generated dispatch table becomes a
`match`. Four `const`-evaluated guards make the dispatch keys unique and the template list type-level,
which together close §6.2 of that spec. It does not add the error channel of §14 item 1, and §4.4 records
why.

## 1. Purpose

A code ref names one template. It has two parts: the package that defines the template, and the
template's name inside that package. Today one `String` holds both parts, joined by a `#`.

Four layers parse that string back apart. `Template::name()` splits it in the guest
(`altcanton-contract/src/lib.rs:24`). `split_code_ref` splits it in the host
(`altcanton-execution/src/wire.rs:7`), at five call sites. The store writes the joined form into a
property called `template_name`, which is not a template name. The proto carries it as one field.

This spec replaces the string with a struct, and deletes every parse.

## 2. The defect

### 2.1 The joined string admits two readings of one value

`derive_contract_id` length-prefixes the joined string (`altcanton-model/src/ids.rs:39`). A contract id
therefore commits to `"a#b#c"` without committing to where the parts divide. The pair `("a", "b#c")` and
the pair `("a#b", "c")` produce the same contract id. Nothing in the model separates them.

### 2.2 The host and the guest already disagree about a two-`#` ref

Given `"a#b#c"`, `Template::name()` returns `"b"`, because it takes the second `#`-separated segment
(`lib.rs:24`). `split_code_ref` returns `("a", "b#c")`, because it splits at the first `#`
(`wire.rs:8-9`). So the host asks module `a` about template `b#c`, and the guest answers about `b`. The
dispatch falls through in silence.

No guest can author such a ref, because each one writes a `CODE_REF` with one `#`. A client
`Command::Create` can carry one, and so can a peer's transaction on the sequencer stream. The
representation permits the disagreement, and no check catches it.

### 2.3 The parse has a silent fallback

`split_code_ref` returns the whole string as both module and template when the string holds no `#`
(`wire.rs:10`). `Template::name()` does the same. So `CODE_REF = "solo"` names a module called `solo`
holding a template called `solo`. That is a deliberate convention, and it is untyped: one value means one
thing or two, depending on its content.

### 2.4 The dispatch table keys on the bare name

The seven WIT exports receive `template: string`, which carries the name without the module. So the
generated table matches on the bare name. Two templates in one module with the same name shadow each
other, and §6.2 of the codegen spec records the hazard. The host asks each component only about its own
templates, which is what makes the asymmetry safe today. The safety rests on a host convention rather
than on a type.

### 2.5 The store property name states something false

`Created` nodes carry `template_name`, and it holds `"counter#Counter"`. Layer 1 §5 already recorded the
problem: "The property name is retained from the indexer schema; it now holds a code reference, not a
template name — a rename to `code_ref` is a candidate, deferred to keep schema churn low."

## 3. The shape of the change

```rust
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct CodeRef { pub module: String, pub name: String }

impl CodeRef {
    /// Arguments are ordered module first, then name. `CodeRef::new("iou", "Iou")`
    /// names template `Iou` in package `iou`.
    pub fn new(module: impl Into<String>, name: impl Into<String>) -> Self;
}

impl std::fmt::Display for CodeRef;      // "module#name", for messages and log lines only
```

`CodeRef` leaves the `string_id!` family in `ids.rs:14`, which keeps generating `PartyId` and
`ContractId`. It keeps every trait that macro derived for it, and it gains `Display`. It loses
`#[serde(transparent)]`; §5.1 states what that changes.

`Template` declares two consts:

```rust
pub trait Template: Serialize + DeserializeOwned {
    const MODULE: &'static str;
    const NAME: &'static str;
    // fn name() is deleted
}
```

`Choice` also declares a `NAME` (`lib.rs:32`), so a type implementing both traits must qualify the const.
The macro always qualifies it, so only hand-written code has to.

## 4. Decisions

The handover of 2026-08-20 listed five open questions. This section answers each one.

### 4.1 The struct reaches the model, the proto, the store, and the id

The pilot chose "all the way into the model", and this spec confirms the blast radius. §5 lists every
layer, including the crates whose change is purely mechanical (§5.10). Nothing keeps a joined string
except `Display`, and `Display` is one-way.

### 4.2 `derive_contract_id` hashes two length-prefixed fields

`put_lp(module)` then `put_lp(name)`, replacing the single `put_lp` at `ids.rs:39`. Every contract id
changes. That costs nothing operationally: every `docker run` in the `justfile` uses `--rm` with no
volume, so no id outlives a container. No test asserts a literal contract id today, so no existing
assertion breaks. §2.1 is the gain.

The field order is unobservable at run time. Every peer runs the same build, and §8.2 records that Layer
3 does not re-derive a received id. §9.1 adds a golden-hash test anyway, because sub-project 3d needs the
derivation to be a stable format rather than a local convention. That test pins the order against later
drift; it cannot prove the order is right, because nothing can.

### 4.3 The WIT exports carry the full code ref, as a record

The WIT world gains `record code-ref { module: string, name: string }`, and all seven exports take it in
place of `template: string`. The `ledger.create` import takes it too. §10 records the spike that proved
this compiles, encodes into a component, and links at run time.

The alternative was to keep the bare name on the exports. It was rejected because §2.4's hazard survives
it, and because the guest would then have no module to match on.

Two `string` parameters were also rejected. A record names its fields at every call site. Two positional
strings of the same type would be ordered by the host at seven separate export call sites, with nothing
to check the order. §5.7 explains why the author-facing Rust trait can still take two `&str`: it has one
caller, not seven.

### 4.4 The error channel of §14 item 1 stays out

Item 1 gives five exports a `result` return type. This spec does not include it, for three reasons.

First, the pilot named the `CodeRef` as the priority, and item 1 is a separate defect with its own
observable behaviour. Second, this change already touches ten crates, four guest crates, and 65
construction sites; adding item 1 would push one pull request past the size a reviewer can hold. Third,
the saving from combining them is smaller than it looks. Item 1 edits five export lines in the WIT and
changes the return expression of arms this spec rewrites anyway. The one real cost paid twice is the
hand-written `probes` table, which is 41 lines.

The five channelless exports therefore keep today's silent answers, and the test that pins them
(`the_five_channelless_exports_stay_silent_for_now`) stays. Item 1 remains the next piece of work.

### 4.5 The generated table becomes a `match`

`Template::MODULE` and `Template::NAME` are associated consts, and an associated const works as a match
pattern. So the per-template exports match on `(module, name)`, and the per-choice exports match on
`(module, name, choice)`. §7 records what the compiler then enforces.

## 5. What changes, layer by layer

### 5.1 `altcanton-model`

`CodeRef` becomes the struct of §3. `derive_contract_id` hashes two fields (§4.2), and its doc comment
gains the second field in its formula.

Dropping `#[serde(transparent)]` changes the JSON shape from `"m#T"` to `{"module":"m","name":"T"}`. No
consumer reads that shape. `Transaction` derives `Serialize`, and no site in the workspace
serde-serializes a `Transaction`; the proto is the wire format. So the change is visible only in this
crate's own tests.

Five existing `CodeRef("m#Iou".into())` constructions become `CodeRef::new("m", "Iou")`: `ids.rs` lines
88, 98, 107 and 117, and `transaction.rs:108`.

### 5.2 `altcanton-proto`

`transaction.proto:18` loses `string code_ref = 2` and gains a **file-scope** message:

```proto
message CodeRef { string module = 1; string name = 2; }
message Create { string contract_id = 1; CodeRef code_ref = 2; /* 3..5 unchanged */ }
```

File scope, not nested inside `Create`, so prost generates `transaction::CodeRef` and a later `Exercise`
or `Fetch` can reuse it. The library names it `tx::CodeRef`, matching how `codec.rs` already names
`tx::Create` and `tx::Value` through `use crate::transaction as tx` (`codec.rs:12`). The tests name the
same type `pb::CodeRef`, through their own `use altcanton_proto::transaction as pb`
(`codec_round_trip.rs:4`). Only the model type is imported by name (`codec.rs:15`), so the two never
clash and no alias is needed.

proto3 makes a message field an `Option` on the Rust side, so `decode` reports
`CodecError::MissingField("Create.code_ref")` when it is absent. That variant already exists, so the
error type does not change. Every hand-built `pb::Create` literal in the tests gains the `Some(..)`
wrapper; §9.1 names the three.

Field number 2 keeps its wire type (2, length-delimited) and changes its meaning. Nothing persists a
`Transaction`. The spec therefore assumes **every peer in a run comes from one build**, and states the
ground for that assumption plainly: the `justfile` has no recipe for either Layer 3 binary
(`altcanton-sync/src/main.rs`, `altcanton-participant/src/main.rs`), so a human starts them by hand from
one working tree. That is the whole guarantee.

Break the assumption and the two directions differ, which is why the assumption is load-bearing rather
than decorative.

- **An old sender to a new receiver** usually fails loudly. prost hands the old string's bytes to
  `CodeRef::decode`, and most first bytes are an invalid field header. Not all: a first byte divisible by
  8 reads as an unknown varint field, which prost skips, and the message decodes to
  `CodeRef { module: "", name: "" }` — the value §8.2 accepts.
- **A new sender to an old receiver** fails silently. `CodeRef{module:"m",name:"T"}` encodes as six bytes
  below 0x80, so an old `string code_ref = 2` accepts them as valid UTF-8 and yields a garbage string.
  Nothing downstream in 3b looks at a code ref, so it reaches `template_name` unexamined.

The codec does not reject an empty `module` or an empty `name`. §8.2 records why, and §9.1 pins the
behaviour.

### 5.3 `altcanton-store`

`Created` nodes carry two properties: `template_module` and `template_name`. `template_name` now holds
the bare name, which is what it always claimed to hold, so §2.5's misnomer goes away without renaming
anything. `template_module` joins the reserved-property lists in `commit.rs:142` and `reads.rs:88`.

Those two lists name the same five strings today. Adding a sixth string in two places invites drift, so
one `const RESERVED_CREATED: &[&str]` inside `altcanton-store` replaces both literals. Two prose comments
enumerate the same strings and are rewritten with them: `commit.rs:135-140` and `reads.rs:87`.

The binding invariant is wider than "the two lists agree". It is: **the read skip list must cover the
structural properties of every writer of a `Created` node, and one of those writers is in another
crate** (`altcanton-view`, §5.4). Unifying the two store lists takes three lists to two. The remaining
cross-crate pair is the one that can leak a structural property into a reconstructed payload, and §9.1
names the test that catches it.

`ContractRow::code_ref` (`reads.rs:119`) changes from `String` to `CodeRef`. `resolve_contract`
(declared at `reads.rs:64`) reads the two properties as **two typed `RETURN` columns**. The clause today
is

```cypher
RETURN c.template_name AS code_ref, properties(c) AS props,
       NOT EXISTS { (c)<-[:CONSUMES]-() } AS active,
       collect(DISTINCT s.party_id) AS sigs, collect(DISTINCT o.party_id) AS obs
```

and it becomes

```cypher
RETURN c.template_module AS module, c.template_name AS name, properties(c) AS props,
       NOT EXISTS { (c)<-[:CONSUMES]-() } AS active,
       collect(DISTINCT s.party_id) AS sigs, collect(DISTINCT o.party_id) AS obs
```

So the `code_ref` alias disappears, along with the `let code_ref: String = row.get("code_ref")` at
`reads.rs:78`. That line uses a type annotation rather than a turbofish, which matters to anyone
searching for it.

Two columns, not two lookups in the `props` map the same query already fetches. The reason is that an
absent property must be loud, and **it is**. Measured, two ways (§10 item 9): neo4rs 0.8 deserializes a
null column into unit, and `String` rejects it, so `row.get::<String>` returns
`Err(InvalidType { received: Unit, expected: "a string" })`. `reads.rs` already wraps a `row.get` error as
`StoreError::Backend`, so the read fails loudly. A `props`-map lookup would instead give an absent key,
which is indistinguishable from an empty module.

neo4rs reports only "Invalid type: unit value, expected a string", which does not say which column was
null, so `resolve_contract` prefixes the property name onto the error. The new test asserts on that,
which is what pins the cause rather than only the variant.

`schema.rs` needs no change: no constraint and no index references `template_name`.

Layer 1 §5 named `code_ref` as the candidate rename. This spec declines it. Keeping `template_name`
makes the property accurate rather than renamed, it matches `choice_name` on `Exercised` nodes, and it
leaves every query that only displays the property working unchanged.

`Exercised` nodes carry only `choice_name`, and `Fetched` nodes carry no code ref, so neither gains a
property.

### 5.4 `altcanton-view`

`pipeline.rs:221` writes both properties. `RESERVED` (declared at `pipeline.rs:32`, its strings on line
33) gains `template_module`. The view
keeps its own list, because its set differs: eight strings after this change, including `choice_name`
and `tmp_tx`.

That const feeds two call sites: `check_payloads` (`pipeline.rs:93`), which returns
`ApplyOutcome::Rejected`, and `write_props` (declared at `pipeline.rs:328`, its check on line 334), which returns
`StoreError::Backend`. The
second is dead for **every** action, not only for a create. `check_payloads` screens a create's keys with
the same empty prefix first (`pipeline.rs:86, 92`) and an exercise's keys with the same `arg.` prefix
(`:87, 92`); `RESERVED` holds no `arg.`-prefixed string, so an exercise can never trip either check; and
a fetch reaches neither.

The check stays. It is defence for a future path that writes properties without screening them first, and
this spec records it as unreachable today so nobody reads its lack of coverage as an omission.

### 5.5 `altcanton-execution`

`wire.rs` loses `split_code_ref` and gains two conversions:

```rust
pub fn to_wit(c: &altcanton_model::CodeRef) -> crate::host::ledger::CodeRef;
pub fn from_wit(c: crate::host::ledger::CodeRef) -> altcanton_model::CodeRef;
```

The asymmetry in ownership follows the generated bindings: the export wrappers take `&CodeRef` and the
`create` import receives an owned one (§10). Named functions rather than `From` impls, because a `From`
impl is legal only inside this crate and `tests/toolchain.rs` has its own `bindgen!` and therefore its
own, distinct WIT type.

**Six signatures change, and all six take `&altcanton_model::CodeRef`.** The model type, not the WIT type
and not two `&str`: `component()` needs the module, each export needs both fields, and `do_create`
records the model value. One type travelling whole is what the change is for.

```rust
// crates/altcanton-execution/src/interp.rs
:37  pub fn party_list_export(ctx: &InterpCtx, code_ref: &CodeRef, which: PartyExport, ..)
:59  pub fn required_parties(ctx: &InterpCtx, code_ref: &CodeRef, which: PartyExport, ..)
:68  pub fn consuming_of(ctx: &InterpCtx, code_ref: &CodeRef, choice: &str)
:76  pub fn precond(ctx: &InterpCtx, code_ref: &CodeRef, contract_arg: &[u8])
:107 pub fn do_create(ctx: &InterpCtx, code_ref: &CodeRef, args: &[u8])
:152 fn run_choice_body(ctx: &InterpCtx, code_ref: &CodeRef, ..)          // private, same change
```

`InMemoryContracts::insert` (`reader.rs:29`) takes an owned `CodeRef`, because it stores one. So its own
construction at `reader.rs:32` goes away. It is not a test-only helper —
`crates/altcanton-participant/examples/demo_layer3.rs:93` calls it — and it has 17 call sites in total.

Inside those bodies, `interp.rs` drops all five `split_code_ref` sites. It passes `&code_ref.module` to
`component()` and `&to_wit(code_ref)` to each export. Two more conversions disappear in the same file and
neither is a parse: `interp.rs:113`'s `record_create(CodeRef(code_ref.to_string()), ..)` becomes
`code_ref.clone()`, and `interp.rs:132`'s `let code_ref = r.code_ref.0.clone();` becomes
`r.code_ref.clone()`.

`host.rs`'s `create` import receives the WIT record and calls `from_wit` once.

`Command::Create` carries a `CodeRef` instead of a `String`, and `run_create_command` (`interp.rs:215`)
takes `&CodeRef`. `reinterpret` clones the typed value.

`neo4j.rs:23` currently converts `ContractRow`'s `String` into a `CodeRef`; the conversion goes away
because `ContractRow` is already typed (§5.3).

`examples/demo.rs` is the Layer 2 demo. It calls `run_create_command` with joined strings at lines 58, 87
and 96. `cargo test --workspace` builds examples, so it is compile-checked, and it prints no code ref, so
§9.3 does not need to look at it.

`tests/toolchain.rs` carries its own `bindgen!` and its own `impl ledger::Host` (`toolchain.rs:24-28`).
One of its four `Host` methods changes: `create` takes the record. `fetch` and `exercise` take a contract
id and `log` a message, so all three keep their `String`. Its three `call_*` sites (lines 43, 44, 46)
build the record inline. Its assertion `call_consuming(.., "Counter", "Nope") == false` is the only place
in the suite that pins a silent fall-through on the real compiled component, so it stays.

`ExErr::MissingModule` keeps its `String`, because a module name is still a plain string.
`ComponentRegistry::get` (`host.rs:126`) still keys on the module name and still returns an
`anyhow::Error`; `interp::component` (`interp.rs:22`) maps it to `ExErr::MissingModule`.

`required_parties` reports `"{which:?} on {code_ref} returned no parties"`, using `Display`. The message
gains the module. The one test that reads it asserts `contains("Signatories")` and `contains("Silent")`,
and both survive.

### 5.6 The WIT world

```wit
interface ledger {
  record code-ref { module: string, name: string }
  create: func(code: code-ref, args: list<u8>) -> string;
  // fetch, exercise, log unchanged
}

world contract {
  use ledger.{code-ref};
  import ledger;                       // still required: `use` imports the type, not the functions
  export signatories: func(code: code-ref, contract-arg: list<u8>) -> list<string>;
  // and the other six, each taking code: code-ref
}
```

The record lives in the `ledger` interface because the world's `use` then reaches it, and because
wit-bindgen aliases it at the guest bindings root as `pub type CodeRef`. §10 records both facts as
measured.

### 5.7 `altcanton-contract`

`Template` declares `MODULE` and `NAME` (§3). `Ledger::create` takes `module: &str, name: &str` in place
of one `code_ref: &str`, because this crate cannot depend on `altcanton-model` — a guest compiles to
`wasm32-wasip1` and links no host crate.

Two adjacent `&str` parameters carry the ordering hazard §4.3 rejects on the ABI. It is acceptable here
and not there, for one reason: this trait has a caller choke point and the ABI has none. `l.create(` is
written exactly once in the guest-facing surface, inside `altcanton_contract::create<T>` (`lib.rs:42`),
which passes `T::MODULE, T::NAME`. Every guest calls `ac::create(l, &tpl)` instead. So no author-written
call site exists to get wrong. On the ABI the host orders the arguments at seven separate export call
sites.

Three `Ledger` impls are hand-written and so could still swap the pair: `MockLedger` in this crate's
tests (`lib.rs:79-80`), the `MockLedger` in `docs/contract-language.md:274` that an author copies, and
`probes`'s (`probes/src/lib.rs:52`). All three are named in §5.8 or §5.11, so none is missed. Every other
impl is macro-generated.

`same_module` is deleted, because a module is now a whole field rather than a prefix. Four public items
replace it:

```rust
/// Byte equality, usable in a `const` assertion. `str::eq` is not const here.
pub const fn str_eq(a: &str, b: &str) -> bool;

/// How many entries hold this template key, and this choice key. §7.1 asserts one.
pub const fn count_pair(listed: &[(&str, &str)], module: &str, name: &str) -> usize;
pub const fn count_triple(listed: &[(&str, &str, &str)], module: &str, name: &str, choice: &str) -> usize;

/// Marks a template as listed in a `guest!` invocation's `templates:` list.
/// The macro implements it. Never implement it by hand.
pub trait Listed {}
```

The `guest!` macro keeps its two `compile_error!` arms and its author-facing surface. Its expansion
changes as §6 describes, and §7.2 explains what `Listed` buys. The test-only `bindings` stand-in
(`lib.rs:11`) gains the `CodeRef` type and the seven new signatures; it must change in the same edit as
the macro, or this crate's own test module does not compile. The rustdoc on `guest.rs` (lines 3-6 and
32-37) describes the string dispatch and the deleted module guard, so it is rewritten with the code.

`author_choice_runs_against_mock_ledger` (`lib.rs:89-102`) asserts `created[0].0 == "sample#Sample"` at
line 99 against a `MockLedger` that records the code ref. The mock records a `(module, name)` pair, and
the assertion becomes `("sample", "Sample")`.

### 5.8 The guest crates

`counter`, `iou`, and `disclosure` each replace one `CODE_REF` line per template with `MODULE` and
`NAME`. The counts are one, one and three. Their `guest!` invocations do not change.

`probes` keeps its hand-written table. Three things in it change:

- each `match` arm key gains the module, so `("Ticker", "Tick")` becomes `("probes", "Ticker", "Tick")`
  and `"Silent"` becomes `("probes", "Silent")`;
- its hand-written `HostLedger::create` (`probes/src/lib.rs:52`) builds the WIT record itself, because no
  macro generates it here;
- its `Naughty` arm (`lib.rs:72`) passes a hand-built
  `bindings::CodeRef { module: "probes".into(), name: "Naughty".into() }` to `imports::create`.

`Naughty`'s module stays `"probes"`. `crates/altcanton-execution/tests/purity.rs:23` reaches it as
`probes#Naughty`, and the trap under test must fire on the import from a pure export, before any registry
lookup. A foreign module here would change what that test measures.

`probes`'s `observers` export still ignores its argument and returns an empty vector. That is the
deliberate omission `adversarial-guests/README.md:24` records, and it stays.

All four `.wasm` fixtures are rebuilt, and all four committed `src/bindings.rs` files are regenerated.
`altcanton-contract` is a path dependency of every guest, so every fixture changes even though `probes`
is the only guest whose table is hand-edited. The four regenerated bindings are large diffs a reviewer
meets in the pull request.

### 5.9 The Layer 3 demo binary

`crates/altcanton-participant/examples/demo_layer3.rs` is compiled Rust. Five bullets cover seven
changed sites:

- `struct Authored`'s `code_ref: String` field (line 65) becomes a `CodeRef`;
- `record()`'s `code_ref: c.code_ref.0.clone()` (line 107) becomes `c.code_ref.clone()`;
- `reader.insert(&c.id, &c.code_ref, ..)` (line 93) passes the typed value, cloned, because `insert`
  takes it by value;
- two `Command::Create { code_ref: "disclosure#Shared".into() }` (lines 124 and 135) become
  `CodeRef::new("disclosure", "Shared")` and `CodeRef::new("disclosure", "Private")`;
- the browser grass style `caption: "{template_name}"` (line 239) now renders a bare name, and the
  guide's embedded Cypher (line 296) returns `c.template_name AS template`, which silently changes
  meaning. Both gain the module: the caption keeps saying which package a node came from, and the query
  returns `c.template_module` as its own column.

An eighth site does **not** change. `println!("… {} …", row.code_ref)` (line 425) keeps compiling and keeps
printing `disclosure#Shared` through `Display`. It is the concrete instance of §8.4's "log lines".

The embedded query is a copy of the Layer 3 query in `docs/demo-cypher.md`. Both change, and nothing
keeps them in step. §12 item 6 files that.

### 5.10 Mechanical changes, no behaviour change

Four crates only construct and carry a `CodeRef`. They never split one, so every edit is a construction
site moving to `CodeRef::new`:

| Crate | Sites |
|---|---|
| `altcanton-validation` | `authorization.rs` (3), `consistency.rs` (2), `projection.rs` (6), `tests/partial_view.rs` (2) |
| `altcanton-testkit` | `src/lib.rs` (3) |
| `altcanton-ledger` | `examples/demo.rs` (2), `tests/end_to_end.rs` (2), `tests/success_criteria.rs` (4) |
| `altcanton-participant` | `tests/apply_loop.rs` (1), plus the demo of §5.9 |

`altcanton-view`'s own tests construct three more (`tests/e2e_multi_participant.rs:90` and `:104`,
`tests/pipeline.rs:266`), and `altcanton-execution` five in `src/builder.rs` (lines 71, 83, 100, 107,
115) plus one in `src/reader.rs:69`. All mechanical.

`altcanton-sync` names no code ref and changes nothing. Ten of the eleven crates are touched.

### 5.11 Docs

`docs/contract-language.md` changes in six places:

- the `Template` block (lines 28-30) declares `MODULE` and `NAME` and drops `name()`;
- the `Ledger` block (lines 61-66) and the `MockLedger` example (line 274) take two `&str`;
- the enforced reserved-name list gains `template_module`. It spans lines 309-310, and `contract_id` is
  on 309, so an edit that touches only 310 misses a name;
- the empty-party-set rule (bullet starting at line 314) says the message names the code ref, not the
  template;
- Current limitations replaces the shadowing bullet (lines 353-357). The collision is now impossible
  inside a `guest!` invocation and still possible in a hand-written table, so the replacement says which
  is which rather than claiming the hazard is gone. The "One template per `code_ref`" bullet (line 352)
  stays, reworded as the packaging convention it is;
- the "Keeping this current" checklist (line 370) names `same_module`, which no longer exists.

`docs/demo-cypher.md` updates every query that filters on `template_name` (lines 80, 124, 237) and the
prose that quotes such a filter (line 41). It describes the second property (lines 14-17) and adds the
module to the display queries (lines 73, 112, 119, 223).

`CHANGELOG.md` gains an entry. `HANDOVER.md` is rewritten for the next session.

## 6. What the macro generates

Each per-template export becomes one `match` over the pair:

```rust
fn signatories(code: crate::bindings::CodeRef, ca: Vec<u8>) -> Vec<String> {
    match (code.module.as_str(), code.name.as_str()) {
        (<Counter as Template>::MODULE, <Counter as Template>::NAME) => tpl_signatories::<Counter>(&ca),
        _ => Vec::new(),
    }
}
```

Each per-choice export becomes one `match` over the triple `(module, name, choice)`.

The expansion carries **no** `#[deny(unreachable_patterns)]`. An earlier draft did, and §7.5 records why
it cannot work: rustc suppresses that lint for code expanded from a macro defined in another crate, which
every guest is. §7.1's `const` assertions do the job instead.

The generated `HostLedger::create` builds the record from two `&str`:

```rust
crate::bindings::alt::contract::ledger::create(
    &crate::bindings::CodeRef { module: module.to_string(), name: name.to_string() }, args)
```

Two allocations per create, inside generated code. That is the cost of the record on the import side.

### 6.1 The per-template set is now the `templates:` list alone

Sub-project 1 built the per-template set as a union: the `templates:` list plus every listed choice's
`Choice::Tpl`. Under `if` chains a duplicate was harmless, because the first block won.

Under a `match` the union produces a duplicate arm for every guest — `counter` lists `Counter`, and
`Increment::Tpl` is `Counter` — and `macro_rules!` cannot deduplicate types. A duplicate arm is dead
code at best. Inside `altcanton-contract`'s own test module the invocation is same-crate, so
`unreachable_patterns` does fire there and the crate would not build warning-free. So the union has to go.

The union existed as a safety net for a template reachable only through a choice. §7.2 replaces the net
with a type-level guard, which is stronger in the precise sense that matters: the case can no longer
arise at all, where the union merely gave it a first-match-wins answer. That makes the union redundant as
well as awkward.

All three converted guests already list every template they define, so none of them changes.

### 6.2 The token-identity property survives

`HANDOVER.md` records the macro's safety argument: the four per-choice exports expand from one repetition
variable with a byte-identical guard, and the three per-template exports expand from the same groups. So
divergence is not something a later edit reintroduces by omission.

The rewrite keeps that property, and simplifies it. Each per-choice match is one `$ch` repetition. Each
per-template match is `$first` plus one `$tpl` repetition, which is two groups instead of three, because
§6.1 drops the choice-derived group. The `Listed` impls of §7.2 are a fourth copy of the same `$first`
plus `$tpl` enumeration. Divergence there fails safe: a missing `Listed` impl gives a false compile
error, never a silent miss.

That property is also why §9.1 samples the miss cases rather than enumerating all of them.

### 6.3 The fall-through messages name both parts

`precond` rejects an unknown template with `"unknown template {module}#{name}"`. `exercise_choice`
rejects an unknown choice with `"no choice {choice} on {module}#{name}"`. The other five exports keep
today's silent answers, per §4.4.

These messages hard-code `#`, and so does `CodeRef: Display` in the model. They cannot share one
implementation: the guest holds the WIT record, and the model type is not in scope there. Two places
spell the separator, on purpose.

### 6.4 An empty `choices:` list

`choices: []` is a documented invocation, and the `compile_error!` arm at `guest.rs:57-59` invites it. The
four per-choice matches then hold only a wildcard arm, and §7.1's choice-key slice is empty and unused.
Measured: both compile clean from a foreign macro. `clippy::match_single_binding` would fire on the
matches, and guest crates sit outside the workspace clippy run.

No test can cover it from inside `altcanton-contract`. A second `guest!` in this crate would declare a
second `HostLedger` and `Component` and call `export!` twice, so the crate's one invocation
(`guest.rs:234`) is all it can have. The accept is forced, not chosen.

## 7. Compile-time guards

Three mechanisms, each with one job.

### 7.1 A colliding dispatch key is a compile error

Two listed templates with equal `(MODULE, NAME)` would shadow each other, and two listed choices with an
equal `(MODULE, NAME, CHOICE)` triple likewise. Two `const fn`s and one assertion per listed item reject
both:

```rust
/// How many entries of `listed` hold this key. The key is unique when the
/// answer is one.
pub const fn count_pair(listed: &[(&str, &str)], module: &str, name: &str) -> usize;
pub const fn count_triple(listed: &[(&str, &str, &str)], module: &str, name: &str, choice: &str) -> usize;
```

The macro builds one slice of template keys and one of choice keys, then asserts a count of one for each
listed item. `concat!` and `stringify!` compose the message at expansion time, so it names the offending
type. Measured across a crate boundary (§10 item 6):

```
error[E0080]: evaluation panicked: guest!: A shares its MODULE and NAME with another listed template
  --> guest.rs:4:1
   | mlib::guest! { templates: [A, B], choices: [C] }
```

A const-evaluation panic is a hard error, not a lint, which is the whole reason this shape works where
`#[deny(unreachable_patterns)]` does not. §7.5 records that measurement, because it is the kind of thing a
later maintainer would otherwise re-derive the hard way.

### 7.2 Every choice's template must be listed, by type

The macro implements `Listed` for each listed template, and asserts the bound for each choice's `Tpl`:

```rust
impl $crate::Listed for $first {}
$(impl $crate::Listed for $tpl {})*

const _: () = {
    $(assert!($crate::str_eq(
        <$tpl as $crate::Template>::MODULE, <$first as $crate::Template>::MODULE),
        concat!("guest!: ", stringify!($tpl), " declares a different MODULE from the first listed template"));)*
    const fn listed<T: $crate::Listed>() {}
    $(listed::<<$ch as $crate::Choice>::Tpl>();)*
};
```

Every path is `$crate::`-qualified, as sub-project 1's assertions already are. `guest.rs` writes
`<$tpl as $crate::Template>::CODE_REF` today, and an unqualified path would resolve only when the guest
happens to have the trait in scope.

Three repetitions, none nested. `macro_rules!` cannot nest a `$tpl` repetition inside a `$ch` one,
because both bind at depth one; §10 item 6 records the exact errors.

The guard is **type-level, not string-level**, and that distinction is the whole reason for it. A string
membership scan would let two different Rust types with equal `MODULE` and `NAME` satisfy each other:
list `A`, give a choice `Tpl = B`, and `signatories` answers as `A` while `consuming` answers as `B`, in
silence. That is exactly the hazard `HANDOVER.md` names as the one this sub-project must close. The trait
bound closes it, because `B` is not `A`.

The diagnostic names both types. Measured (§10 item 7):

```
error[E0277]: the trait bound `B: Listed` is not satisfied
help: the trait `Listed` is not implemented for `B`
help: the trait `Listed` is implemented for `A`
... in this macro invocation
```

A guest that forgets a template no longer loses three exports in silence — it fails to compile, and the
error names the type to add.

The orphan rule adds a bonus. `impl Listed for X` compiles only when `X` is local to the guest crate, so
listing an imported template fails too. That message is about coherence rather than about packaging, so
§7.3's module guard is still the one that says what the author did wrong.

> **Superseded on 2026-08-22.** Sub-project 5 removed that bonus on purpose: the marker became
> `ListedIn<AltcantonGuest>` so a component crate can list a template a library crate defines, which
> is the whole cross-package pattern. See
> `docs/superpowers/specs/2026-08-21-altcanton-cross-package-design.md` §4.
>
> **The bonus was load-bearing, and its removal opened a hole.** Guard 1 compared each listed
> template against the *first* listed one, so the first was never checked, and the orphan rule had
> been covering that by accident. A crate could then list only a foreign template and compile clean.
> Guard 1 now compares every listed template against `crate::__ALTCANTON_MODULE`, which states the
> rule instead of inheriting it. `tests/ui/guard1_foreign_module_listed_first.rs` pins the case that
> used to slip through. Found by review of PR #35.

### 7.3 The module guard stays

The `str_eq` assertion above is sub-project 1's module guard, with `str_eq` in place of `same_module`. It
is kept deliberately, and §14 item 3 of the codegen spec expected it to go.

The reason to keep it: §7.1 and §7.2 dispose only the hazards they were written for. A foreign template
can no longer hijack a bare-name row, and it can no longer be reached through a choice. Its arm becomes
dead instead. Under every registration in the tree the host reaches a component through
`ComponentRegistry` keyed on one module name (`host.rs:126`), so a second module's arms are never
selected. Without the guard the author gets no signal at compile time and none at run time. With it,
listing a foreign template stays a compile error with an authored message.

Sub-project 1 had **two** module assertions: `$tpl` against `$first`, and each choice's `Tpl` against
`$first`. §7.2 keeps only the first. The second is not lost, and the argument spans two guards: every
choice's `Tpl` must be `Listed`, and every `Listed` template is asserted same-module as `$first`. So the
two guards are not independently deletable, which §8.1 records.

### 7.4 What no guard catches

- **A hand-written table.** `probes` keeps one on purpose (§5.8), and `docs/contract-language.md:186`
  tells an author that `adversarial-guests/` does. A hand-written table gets no guard at all. This is why
  §5.11 replaces the shadowing limitation rather than deleting the idea. Inside a `guest!` invocation §7.1
  rejects a duplicate template key and a duplicate choice key, and §7.2 rejects a choice whose template is
  a different type with the same key. Outside one, nothing does.
- **Two components claiming one `(module, name)`.** Nothing compares across packages. §11 rules out the
  cross-package test that would notice.
- **A `MODULE` that disagrees with the name the host registers.** `ComponentRegistry::new` takes a
  caller-supplied `Vec<(String, PathBuf)>` (`host.rs:110`), and every call site hard-codes the string
  separately. The guards prove only that a guest's templates agree with each other. A mismatch is
  detectable but mis-attributed: a create rejects loudly through `precond`, and an exercise reaches
  `consuming` first, which has no error channel, so it reports `"Controllers on … returned no parties"`.
  That is the item-1 defect §4.4 defers.

### 7.5 Why the `unreachable_patterns` lint cannot do this job

A duplicate `match` arm is the obvious way to catch a colliding key, and it does not work here. rustc
suppresses `unreachable_patterns` for code expanded from a macro defined in **another** crate, and every
guest is another crate. Measured (§10 item 5), with controls:

| Configuration | Result |
|---|---|
| a hand-written `match` with duplicate arms | `error: unreachable pattern` |
| the same macro, defined and invoked in one crate | `error: unreachable pattern` |
| the same macro, defined in a foreign crate | **silent** |
| foreign macro, plus `--force-warn unreachable_patterns` | **silent** |
| foreign macro, plus `#![deny(unreachable_patterns)]` in the guest | **silent** |
| foreign macro, duplicate **literal** `&str` patterns, no consts | **silent** |

The last row is the control that matters: the suppression is not about associated consts and not about
const evaluation. Nothing on the guest side reinstates the lint.

So a `guest!` that relied on the lint would guard exactly one invocation in the workspace —
`altcanton-contract`'s own test module, which is same-crate — and no guest an author writes. §7.1's
`const` assertions replace it, because a const-evaluation panic is a hard error that crosses the crate
boundary.

One thing the lint still does, and it is why §6.1 matters: inside `altcanton-contract`'s own test module
the duplicate arm a per-template union would create *does* warn. So the union could not stay even if it
were harmless for guests.

What remains inexpressible is narrower than a quadratic comparison. A *nested pairwise* repetition cannot
be written in `macro_rules!` (§10 item 7), and const evaluation cannot compute a message. §7.1 works
around both: it counts against a slice built by one flat repetition, and it composes the message with
`stringify!` at expansion time.

## 8. Accepted risks

### 8.1 No test proves any of the four guards fires

§9.3 of the codegen spec declined `trybuild`, because expected-stderr files pin exact diagnostic text and
break across compiler versions. This spec declines it for the same reason. So a future edit could delete
a guard and no test would notice. There are four:

- §7.3's `str_eq` module assertion;
- §7.1's template-key collision assertion;
- §7.1's choice-key collision assertion;
- §7.2's `Listed` impls and its bound assertion.

All four are `const`-evaluated or type-level, so all four cross the crate boundary and all four are
silent to the test suite. §7.5 records the one guard this spec considered and rejected — the
`unreachable_patterns` lint — which would have been worse than untested, because it is inert.

The exposure is bigger than in sub-project 1. §6.1 removes the per-template union **because** §7.2
exists, so a silent later deletion re-opens the exact hole §6.1 argued was closed. §7.3 records that the
`str_eq` and `Listed` guards are not independently deletable, which is one more property than either
states alone. And `str_eq`, `count_pair` and `count_triple` are all `pub`, so deleting an assertion leaves
each of them compiling and its unit tests passing.

This is a gap with no test. It carries forward the accept the pilot gave at the 2026-08-20 design gate
for sub-project 1 §9.3, and it is **flagged for the pilot to confirm at the merge gate**. §12 item 6
files the follow-up issue; at spec-approval time that filing is a promise the plan keeps, not a filing.

### 8.2 An empty module or name stays representable

The codec accepts `CodeRef { module: "", name: "" }` from a peer. A check there would buy nothing.
Conformance is the only thing that can detect a code ref naming code that does not exist, and Layer 3
sub-project 3b does not re-interpret a received transaction. A peer can already send
`module: "counter", name: "Nope"`, which no length check catches. Sub-project 3d carries the verdict path
that closes both, and that sub-project is not yet specified.

Locally the failure is loud. `interp::component` turns an unknown module into `ExErr::MissingModule`, and
an unknown name rejects through `precond`. `error_kinds.rs:13` already asserts the first.

§9.1 adds a test that decodes an empty pair successfully, so the accepted behaviour is visible in a diff
if a later edit changes it. That pins today's acceptance; it is not evidence the gap is harmless.

Like §8.1, this is **flagged for the pilot to confirm at the merge gate**, and §12 item 6 files it. The
accept it carries forward is the one the pilot gave when 3b shipped without re-interpretation.

### 8.3 A running demo database holds the old shape

`resolve_contract` reads `template_module` as its own column (§5.3), so a `Created` node written before
this change makes the read fail with `StoreError::Backend`. That is the loud outcome, it depends on the
neo4rs assumption §5.3 names, and §9.1 pins it.

Reaching it is unlikely. Nothing persists across a container restart, because every `docker run` in the
`justfile` uses `--rm` with no volume. `resolve_contract` is keyed on `contract_id`, and every id changes
(§4.2), so a fresh run never asks for an old node. `HANDOVER.md` already tells a reader to restart the
demo databases for a clean run.

### 8.4 `Display` reintroduces the joined form for humans

`CodeRef: Display` renders `module#name`. It exists for error messages and for log lines, and
`demo_layer3.rs:425` is the one log line that uses it. Nothing parses it back, and this spec adds no
`FromStr` and no `parse`. A later reader who needs one must decide what an absent separator means, which
is the question §2.3 leaves behind.

## 9. Testing

### 9.1 New and changed unit tests

**`altcanton-model`**

- `derive_contract_id` gives different ids to `("a", "b#c")` and `("a#b", "c")`. This is §2.1, and it is
  the test that proves the two-field hash.
- `derive_contract_id` changes when the module alone changes, and when the name alone changes.
- one golden test pins the byte format. Input: `Seed([7u8; 32])`, `create_index` 0,
  `CodeRef::new("m", "Iou")`, `canon(json!({"amount": 5}))` using the helper at `ids.rs:68`, signatories
  `["alice"]`, observers `[]`. The expected 64-character hex is captured from the first green run and
  pasted in. It cannot prove the field order is right — §4.2 says nothing can — it proves no later edit
  changes it, which is what sub-project 3d needs. This is the workspace's first literal contract id, and
  §4.2's "no existing assertion breaks" stays true because it is new.
- `CodeRef` round-trips through serde as two fields, and serializes to `{"module":..,"name":..}`.
- `Display` renders `module#name`.

**`altcanton-proto`**

- **directional, not round-trip.** A round-trip test cannot fail on a symmetric swap of the two fields,
  because both are `String` and both ends share the codec. So one test decodes a hand-built
  `pb::CodeRef { module: "m", name: "T" }` and asserts `CodeRef::new("m", "T")`, and one test calls
  `encode` on a `Create` holding `CodeRef::new("m", "T")`, walks `pb.roots[0].kind` to
  `pb::action::Kind::Create(c)`, and asserts `c.code_ref.unwrap().module == "m"`. Use
  `codec::encode` (`codec.rs:145`), which returns the proto type. This is the file's first call to
  `encode`: every existing test there goes through `decode`.
- a `Create` whose `code_ref` is `None` decodes to `CodecError::MissingField("Create.code_ref")`. The
  fixture keeps one signatory: `proto_to_action`'s Create arm is a struct literal (`codec.rs:122-127`)
  evaluated in field order, so `code_ref` is checked before `signatories`. A fixture copied from the
  neighbouring empty-signatory test would assert the wrong variant.
- a `Create` whose `code_ref` holds two empty strings decodes successfully, pinning §8.2.
- three existing hand-built `pb::Create` literals gain the `Some(..)` wrapper: `codec_round_trip.rs:90`,
  `:108`, `:158`.

**`altcanton-execution`**

- `to_wit` and `from_wit` each assert field identity, not only a round trip. Same reason as the codec: a
  swap in both directions round-trips cleanly.
- `tests/disclosure.rs:97` asserts `child.code_ref.0 == "disclosure#Revealed"` and becomes
  `child.code_ref == CodeRef::new("disclosure", "Revealed")`. It is stronger evidence than the unit test:
  the value it reads came from the guest calling `ledger::create` inside a choice body, so it travelled
  through the WIT record and `from_wit`. It is the only end-to-end `from_wit` path.
- `tests/neo4j_reader.rs:41` asserts `resolved.code_ref == CodeRef("m#Iou".into())` and becomes
  `CodeRef::new("m", "Iou")`. It is the only test of the store-to-execution reader path, which is where
  `neo4j.rs:23`'s wrap goes away.
- `tests/metadata.rs` (lines 28, 30, 31, 38) and `tests/purity.rs:23` call the changed public functions
  directly with joined strings, and move to `&CodeRef::new(..)`.
- every other change in §5.5 is signature-only and covered by §9.2. The counts: 17
  `InMemoryContracts::insert` call sites, 15 `run_create_command` call sites, and nine `CodeRef`
  constructions in `src/` — five in `builder.rs`, one in `reader.rs:69`, and three that disappear
  (`reader.rs:32`, `neo4j.rs:23`, `interp.rs:113`).

**`altcanton-contract`**

- `str_eq` separates equal, differing, and prefix-colliding pairs (`"counter"` against `"count"`).
- `count_pair` and `count_triple` each return one for a unique key, two for a duplicated one, and zero
  for a key that is absent. These are the three answers §7.1's assertion distinguishes.
- the existing macro tests move to the new signatures: every per-template export answers for a listed
  template; every per-choice export answers for a listed choice; the five channelless exports stay
  silent; and the two loud tests stay. `an_unknown_template_is_rejected_by_precond_and_named`
  (`guest.rs:288-291`) asserts `err.contains("Nope")`, and
  `an_unknown_choice_is_rejected_by_exercise_choice_and_named` (`guest.rs:294-298`) asserts
  `err.contains("Ghost")`. Both survive §6.3's new messages unchanged, so each is a signature edit only.
- the miss cases. One case per export family and dimension rather than per export, justified by §6.2:
  each family's arms expand from one repetition with a byte-identical guard, so a miss that reaches the
  wildcard in one export reaches it in the others.
  - foreign module on `precond` — loud. This case owns the assertion that the message holds both the
    module and the name.
  - foreign module on `exercise_choice` — loud.
  - foreign module on `signatories` — silent, empty.
  - foreign module on `consuming` — silent, false.
  - known module, unknown name, on `controllers` — silent, empty. Untested in any form today.
- `author_choice_runs_against_mock_ledger` asserts the mock recorded `("sample", "Sample")`.
- `a_template_known_only_through_a_choices_tpl_still_gets_its_rows` is **kept**, renamed
  `a_choices_template_is_listed_and_answers`. Its fixture `Ping` joins the `templates:` list, because
  `Tick::Tpl` is `Ping` and §7.2 would otherwise reject the test module's own invocation. Its three
  assertions then become the positive evidence for §7.2, and they are the only coverage of
  `Ping::observers` and `Ping::precond`. Only the signature changes.

Two existing tests are deleted, each with the function it covers: `same_module_separates_packages`
(`guest.rs:319-325`), replaced by the `str_eq` tests, and `wire::tests::code_ref_split`
(`wire.rs:22-25`), which is the visible end of §2.3's `("solo", "solo")` fallback.

A green `cargo test -p altcanton-contract` does not prove the macro compiles in a guest. The `bindings`
module it expands against is the hand-written stand-in (`lib.rs:11`), and drift between its `CodeRef` and
wit-bindgen's shows up only in `just build-contracts`. §9.2 is what catches that.

**`altcanton-store`**

- `created_node_has_native_typed_properties` (`integration.rs:245`) is the **directional** test for the
  two properties, because its Cypher reads them by name. Its create uses `CodeRef::new("m", "Iou")`, so
  the assertions are `template_module == "m"` and `template_name == "Iou"`. Nothing else in the workspace
  pins the on-node value, so this is the only place §2.5 is verified. The test asserts nothing about
  either property today, so this is new coverage inside a test named for payload typing.
- `resolve_contract_returns_code_ref_and_arguments` (`integration.rs:77-97`) asserts the typed `CodeRef`.
  It already covers the happy path and the `Ok(None)` path in its last two lines.
- **new:** a `Created` node written by raw Cypher with `template_name` and no `template_module` makes
  `resolve_contract` return `Err(StoreError::Backend(_))`. That is the third path, and it separates
  §8.3's stated behaviour from a silent empty module. It rests on the neo4rs assumption §5.3 names.
  `reads_active_and_archived_and_unknown` (`integration.rs:31`) already seeds nodes the same way
  (lines 36 and 40) and stays green, because `contract_info_async` reads neither property. Those seeds do
  not need fixing.
- `create_payload_field_colliding_with_reserved_name_is_rejected` (`integration.rs:268`) asserts one key
  today, `{"offset": 7}`. It gains a second, a payload field named `template_module`. The transient key
  lives in its own test (`integration.rs:281`), which does not change.
- `resolve_contract_reconstructs_original_json` (`integration.rs:228`) asserts `row.arguments` by exact
  equality at line 239, so an unskipped `template_module` fails it. Together with the bullet above, these
  are the two paths of the shared `RESERVED_CREATED` const: the write guard and the read skip. The
  equality must stay an equality.

**`altcanton-view`**

- `stored_contract_reads_back_with_its_payload_intact` (fn at `tests/pipeline.rs:171`) is the only test
  that reads a stored contract back, and it does so through `resolve_contract`. Its assertion at line 178
  becomes `row.code_ref == CodeRef::new("m", "T")`. It also gains a raw-Cypher read of the two properties
  by name, so the assertion is directional. This is the only cross-crate check that the view's writer
  (`pipeline.rs:221`) and the store's reader (`reads.rs:69`) agree on both properties, and §12 item 1
  names the same line.
- `payload_field_colliding_with_a_structural_property_is_rejected` (fn at `tests/pipeline.rs:279`)
  iterates a hand-written key list at line 282. It gains `"template_module"`. Without that, a typo in
  `RESERVED` is caught by nothing.

### 9.2 The existing suite over regenerated fixtures

This is the primary coverage, as it was for sub-project 1. `just build-contracts` rebuilds all four
fixtures, and `cargo test --workspace -- --test-threads=1` runs everything. Docker must run.

`conformance` is the load-bearing suite. It re-runs a transaction and compares the result byte for byte,
including contract ids, which now hash two fields. So it proves that the host, the guest, the macro, and
the id derivation all agree.

The baseline measured on this branch tip, before any edit, is **191 passed, 0 failed, 1 ignored across
53 binaries**, with `cargo test --workspace -- --test-threads=1` exiting 0.

### 9.3 The demo is a consumer no test replaces

`just demo-layer3` runs the `disclosure` guest through the real pipeline into two Neo4j databases. It is
the only consumer of two fixtures no test runs, it exercises the browser guides, and it exercises the
Cypher in `docs/demo-cypher.md`. Four of §5.9's five changed sites are compile-checked; the caption
string and the embedded Cypher are checked by nothing else.

So the plan runs the demo and reports what the graph shows: both properties on every `Created` node, the
node captions, and the guide query's columns. The guide query returns `c{.*} AS properties`, which
already shows `contract_id`, `template_name` and `offset` alongside the payload. It now also shows
`template_module`. That is pre-existing noise, not a regression.

## 10. Verified by spike

Measured on `feature/typed-code-ref` at `744af92`, then reverted. Items 1 to 4 were measured in the
repository; items 5 to 8 in standalone files under the session scratchpad.

1. **The WIT record compiles, encodes, and links.** `record code-ref { module, name }` in the `ledger`
   interface, `use ledger.{code-ref}` plus `import ledger;` in the world, and all seven exports taking
   it. `cargo component build --release` produced a valid `counter_guest.wasm` component.
   `cargo test -p altcanton-execution --test interpret` then passed both tests against it, including the
   nested create inside a choice body.
2. **Host bindings.** `bindgen!` generates `alt::contract::ledger::CodeRef` with `module: String` and
   `name: String`. The seven export wrappers take `&CodeRef`. The `create` import receives an owned
   `CodeRef`. Exactly eight call sites in `host.rs` and `interp.rs` change. `tests/toolchain.rs` changes
   one `Host` method and three call sites, against its own `bindgen!` type.
3. **Guest bindings.** wit-bindgen writes `pub type CodeRef = alt::contract::ledger::CodeRef;` at the
   bindings root, so the macro names the type as `crate::bindings::CodeRef`. The `Guest` trait methods
   take an owned `CodeRef`; `ledger::create` takes `&CodeRef`.
4. **The spike is not re-measurable in the tree**, because it was reverted. A reader re-running item 1
   must re-apply the WIT change first.
5. **Associated consts work as match patterns, and `unreachable_patterns` does not cross a crate
   boundary.** `match (m, n) { (<T as Template>::MODULE, <T as Template>::NAME) => .. }` compiles and
   matches; a three-element tuple behaves the same way. A hand-written duplicate arm errors under
   `deny`, and so does a macro-generated one when the macro is defined in the **same** crate. From a
   macro defined in another crate the diagnostic is **absent**: silent with `deny` inside the expansion,
   silent under `--force-warn unreachable_patterns`, silent with `#![deny(..)]` at the guest's crate
   root, and silent for duplicate *literal* `&str` patterns with no consts involved. §7.5 tabulates the
   controls. Measured in a two-crate probe: `templates: [A, B]` with equal `MODULE` and `NAME` compiled
   clean and printed `A`'s answer.
6. **The `const` collision guards fire across a crate boundary.** With `count_pair`/`count_triple` over
   two key slices, a duplicate template key gives `error[E0080]: evaluation panicked: guest!: A shares
   its MODULE and NAME with another listed template`, and a duplicate choice key gives the same shape
   naming the choice. Both point at the `guest!` invocation. The positive shapes compile clean:
   `disclosure`'s three templates with two choices, and `templates: [A], choices: []` — where the choice
   slice is empty and unused, with no diagnostic.
7. **The nested `const` assertion does not compile.** Repeating `$tpl` inside a `$ch` repetition fails,
   with a diagnostic that depends on the template count: `error: meta-variable 'ch' repeats 1 time, but
   'tpl' repeats 0 times` for a one-template guest, which is `counter` and `iou`, and `error: attempted
   to repeat an expression containing no syntax variables matched as repeating at this depth` for a
   two-template guest. Adding `$first` to the disjunction does not help; both metavariables bind at
   depth one. This is why §7.1 counts against a slice instead.
8. **The `Listed` bound closes the two-types case and names both types.** With `impl Listed` for each
   listed template and `const fn listed<T: Listed>()` called in a `const` block, a choice whose `Tpl` is
   unlisted gives `error[E0277]: the trait bound 'B: Listed' is not satisfied`, with `help: the trait
   'Listed' is not implemented for 'B'` and `help: the trait 'Listed' is implemented for 'A'`. Measured
   cross-crate. The positive cases compile: one template with a choice on it, `disclosure`'s three
   templates with two choices, and a listed template with no choices. A guest listing a template from
   another crate is rejected by the orphan rule, `error[E0117]`. A `TypeId`-based const comparison is
   **not** available: `PartialEq` is not a const trait on this toolchain. (**The `E0117` half is
   superseded**; see the note in §7.2.)
9. **neo4rs 0.8 errors on a null column.** `Row::get` (`src/row.rs:163`) delegates to `BoltMap::get`
   (`src/types/map.rs:45`), which returns the value for a present key. `String`'s `deserialize_string`
   (`src/types/serde/typ.rs:425-479`) has no arm for `BoltType::Null` and falls through to `unexpected`
   (`:768`), which maps `Null` to `Unexp::Unit` and returns `Err`. Measured against the workspace's own
   resolved 0.8.0: `get::<String>` on a null column gives
   `Err(InvalidType { received: Unit, expected: "a string" })`, and on an absent column
   `Err(NoSuchProperty)`. Both are loud, so §5.3 is safe either way.

## 11. Non-goals

- No error channel on the five silent exports. §4.4 gives the reasons; §14 item 1 keeps it.
- No cross-package test and no shared library crate. Those are §14 items 4 and 5.
- No typed client command payload. `Command::Create` still carries a `serde_json::Value`.
- No change to the `guest!` macro's author-facing surface. §12 item 5 records the alternative.
- No change to the payload encoding, and no new payload read path. The trigger
  `docs/contract-language.md` names stays untripped.
- No `FromStr` and no `parse` on `CodeRef`.
- No new validation check, no new `RejectionReason` variant, no new integrity condition.
- No contract keys, no interfaces, no generic templates.
- No reformatting. `cargo fmt --all --check` reports 450 diffs across 67 files on this branch tip, which
  is the repo's compact style and not drift. `HANDOVER.md` records 422, measured at an earlier commit.

## 12. Open points for the plan

1. **Order of work, and the couplings that bite.** The model type has to change before anything holding
   it compiles, so the workspace cannot stay green across every task. The plan states which tasks leave
   it red and what each one's exit criterion is instead. Three couplings deserve naming.
   - `Neo4jStore::resolve_contract` is one reader with two writers, `commit.rs:128` and
     `pipeline.rs:221`, in two crates. If the reader starts requiring `template_module` before the view's
     writer supplies it, `crates/altcanton-view/tests/pipeline.rs:176` fails for a reason that looks
     unrelated. That test's own assertion at line 178 changes too. Those edits belong in one task.
   - The WIT, the bindings and the fixtures form a chain. The moment `contract.wit` changes,
     `altcanton-execution`'s `bindgen!` regenerates, and `host.rs`, `interp.rs` and `tests/toolchain.rs`
     must change in the same edit. No guest compiles until `altcanton-contract` has `MODULE` and `NAME`.
     Between the WIT edit and `just build-contracts`, every `altcanton-execution` integration test fails
     at **instantiation** against a stale `.wasm`, not at compile time. That red looks nothing like a
     type error, and `cargo test` alone cannot clear it.
   - `altcanton-contract`'s test-only `bindings` stand-in must change in the same edit as the macro.
2. **`tests/toolchain.rs`.** It keeps its own `bindgen!` today. The plan decides whether that stays, or
   whether it reuses the host crate's generated types.
3. **The `justfile`.** §8.3 makes stale demo data a loud failure that is hard to reach. The plan decides
   whether the `neo4j-layer3` recipe gains a comment, or whether the handover alone carries it.
4. **The `HANDOVER.md` fmt figure.** It says 422 and the tree says 450. The plan corrects it while
   rewriting the handover.
5. **A grouped macro surface, recorded and not taken.** Writing `guest! { Counter => [Increment, Recur],
   Note => [] }` would bind each choice under its template, which makes `$ch` a depth-two metavariable —
   measured, and it expands cleanly. The per-template arms would then be exactly the group heads, and the
   union problem would not exist. The trade is not free. The grouped form introduces a hazard the flat
   form cannot have: a choice written under the wrong template's group compiles, and the arm then
   dispatches that choice against a contract argument of the wrong type. That needs its own depth-two
   agreement assertion, and the failure it risks is a silently wrong dispatch rather than a missing one.
   §7.2's `Listed` guard removes the flat form's remaining weakness, which shifts the comparison further.
   It changes a public interface and rewrites three guest invocations, so the pilot decides it.
6. **One follow-up issue to file**, covering three conceded gaps that share a cause — no mechanism keeps
   two things in step, and no test notices:
   - §8.1's three deletable guards, with `trybuild` as the option the pilot decides;
   - §8.2's accepted empty module and name, until sub-project 3d;
   - §5.9's duplicated Layer 3 query, in `docs/demo-cypher.md` and in the demo binary's guide slide.
The neo4rs null-column question this section used to carry is answered; see §10 item 9.
