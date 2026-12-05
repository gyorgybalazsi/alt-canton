# The payload encoding — typed values across the WIT boundary

**Date:** 2026-08-22
**Branch:** `design/payload-encoding`
**Baseline:** `main` at `9824086`, the merge of PR #46. Every code reference and every
measurement below was taken at that commit.

**Status:** built, then superseded in part. Its flat model, five kinds and "payloads are flat"
(§5.2), was a limit of the Neo4j store. The nested payload values design
(`2026-12-01-altcanton-nested-payload-values-design.md`) replaced it with sixteen nested kinds, a
self-describing canonical encoding and a WIT arena. What this document decided about JSON leaving
the payload path, and about checking identity at the host boundary, still holds.

## 1. Purpose

**Today** alt-canton carries contract payloads as opaque JSON across the WIT boundary. The
2026-07-11 boundary design records that as a deliberate divergence from Daml-LF, with the
canonical encoding **deferred**. This spec takes that deferred decision.

**After this change** a payload is a **typed value**. The guest emits it, the host stores
it, the hash consumes it, and the Layer 3 wire carries it. JSON leaves the payload path
entirely.

### 1.1 Where JSON goes, and where serde stays

Every row that carries a **payload** stops being JSON. The last two rows are not payloads,
and they are the only places serde survives.

| What | Today | After |
|---|---|---|
| A payload crossing guest to host | JSON bytes | typed WIT value |
| A payload in Neo4j | native properties, lowered from JSON | native properties, direct |
| A payload feeding the contract-id hash | JSON, then lowered | the field map itself |
| A payload on the Layer 3 wire | protobuf, lowered from JSON | protobuf, direct |
| A **choice result** | author-chosen bytes | typed leaf list (§7) |
| The **transaction tree** | a typed Rust tree, payloads aside | a typed Rust tree, no serde at all |

**The transaction tree was never JSON.** It is already a typed Rust tree: `Action` is an
enum, `Exercise.consequences` is a `Vec<Action>`, and every id and party set is a newtype.
Its only `serde_json::Value` fields were the payloads, and this change replaces those with
`FieldMap`.

**Its serde derives go with them.** `Serialize` and `Deserialize` come off `Transaction`,
`Create`, `Exercise`, `Fetch` and `Action`.

Nothing in the repo serializes any of them — every serde round-trip in the tree is a
payload. The uses a derive would serve are covered elsewhere: the client-facing wire is
protobuf, and `Debug` still prints a tree for a human. Removing them also removes the
phrase that made a reader take this tree for JSON.

Measured: every workspace library builds without them. Whether a test round-trips a
transaction is **unverified**, because the spike's test surfaces are unconverted.

`PartyId`, `CodeRef`, `Seed` and `NonEmpty` keep their derives. Their own tests round-trip
them on purpose.

**In a guest, `serde_json` disappears.** Not as a dev-dependency escape hatch — with the
result channel typed too (§7), no payload path and no result path uses it. That is what
produced the measured 46.8% fixture cut.

## 2. Why now

`docs/contract-language.md` states the trigger. A new payload **read** path is the signal
to act, and a sub-project that adds one settles the encoding first.

Layer 3 sub-project 3c adds one. Its submission service reads a command's arguments off the
wire and rebuilds what contract code deserializes. 3c is blocked until this lands. The codegen
spec's §14 item 5 was checked against the same rule and passed, because serializing is a
write path.

## 3. Requirements

The pilot set two, and they are compatible.

1. **The internal wiring is type safe.** The host-to-guest boundary carries typed values,
   not opaque bytes.
2. **Adding a contract package recompiles nothing.** This binds the **host and the
   participant**. A client may compile against a package's types, which `create_args` and
   `exercise_args` already do.

They hold together because each side needs only its own type knowledge. The host handles a
closed set of value kinds. The guest handles its own Rust structs, and it compiles per
package anyway. A new package brings new record shapes, never new kinds.

**One limit follows, and the pilot accepted it on 2026-08-22.** A contract-specific type
error can only be a runtime error in the host. The goal is a checked, precise error at a
defined point, before contract code runs. Requirement 2 rules out anything stronger.

## 4. What is measured

Every claim in this section was run at `9824086`. None is predicted.

**WIT forbids recursive types.** A `variant value` with an `items(list<value>)` case fails
to build: "type `value` depends on itself". A flat `list<leaf>` shape compiles and
generates bindings. So a value tree crosses the boundary flattened, and today's dotted-path
field map is forced rather than chosen.

**The field map models a record, and only a record round-trips.**

```
            null -> {}
              {} -> {}
               5 -> {"":5}
      {"a":null} -> {}
```

**A unit struct rejects what the field map returns.** `null` decodes; `{}` fails with
"invalid type: map, expected unit struct". `Archive`, `Increment`, `Recur`, `Tick` and
`Mute` are unit structs, and `demo_layer3.rs` now calls `exercise_args(&Archive)` through
the typed helpers. That failure is what forced this whole decision.

**It is a failure of serde over JSON, not of unit structs.** The derive uses neither. For
`struct Archive;` it emits no leaves and rebuilds the value from the type, so nothing is
ambiguous and no contract needs a dummy field. The encoding fixes the bug that prompted it,
with no author-visible workaround.

**`Option` already round-trips, and the July design overstates its ambiguity.**
`Option<Vec<i64>>` distinguishes `None` from `Some(vec![])`: an empty list is a *present*
leaf. The genuine residue of Open Point #4 is one case — **an empty nested record has no
representation**, and decoding fails with "missing field".

**Nested `Option` corrupts silently.** `Some(None)` round-trips to `None`. The value
changes and nothing errors.

**Issue #36's mechanism.** `serde_json` turns `NaN` and `Infinity` into `null` before
lowering, so they never reach the float check and the field disappears. An ordinary float
is rejected with a clear message. A non-finite one is dropped in silence.

**A sealed trait bound restricts field types, and a syntactic check cannot.** `f64` is
rejected; `type Money = f64` is rejected and names `f64`; `HashMap<String, i64>` is
rejected. A downstream `impl PayloadField for MyLocalType` is rejected **by the seal**, not
by the orphan rule. The two were tested separately, because this repo has confused them
before.

**`neo4rs` 0.8 can store a temporal, through chrono only.** `BoltDateTime`'s fields are
`pub(crate)`, and its one public constructor is `From<chrono::DateTime<FixedOffset>>`.
chrono 0.4.45 is already in the tree via neo4rs, so it becomes a new **direct** dependency
of `altcanton-store`, not a new compiled one.

**Dropping serde nearly halves a fixture.** Measured by the spike on branch
`spike/payload-encoding`: `counter_guest.wasm` goes from 196,168 bytes to 104,356, a 46.8%
cut. Both are clean release builds in one worktree at one path, because issue #30 records
that the fixtures are path-dependent.

**The deletion is larger than the addition.** `crates/altcanton-model/src/fieldmap.rs`
holds 166 lines of production code, and tests begin at line 167. The JSON machinery is
**126 of those 166**. Lowering to a field map takes 59 lines, rebuilding JSON takes 50, and
the error type only lowering can raise takes 17.

## 5. The model

### 5.1 One value model, four forms

"One representation end to end" settles the **model**, not a single byte string. A payload
is one typed value, and four forms project it. Each is derived mechanically, and tests pin
the agreement between them.

| Form | Where it is used | Status |
|---|---|---|
| Typed leaves, as WIT types | guest to host | new; WIT forbids recursion, so leaves are flat |
| Dotted native properties | Neo4j | exists; its kinds now cap the model |
| Canonical bytes | contract id hashing, conformance | exists; gains a `timestamp` tag |
| Protobuf `FieldEntry` list | the Layer 3 wire | exists; gains a timestamp variant |

**Canonical bytes are the hashing form only.** `canonical_bytes` already sorts leaves and
writes `path`, tag and value with length prefixes. It does not cross the WIT boundary.
Sending canonical bytes there would restore `list<u8>`, which requirement 1 rejects because
the Component Model would then check nothing.

### 5.2 Five kinds, capped at what a Neo4j property holds

Neo4j constrains this, and the pilot chose to be constrained by it rather than to store a
canonical blob beside the properties.

| Kind | WIT scalar variant | Neo4j property | Rust types |
|---|---|---|---|
| `boolean` | case over `bool` | Boolean | `bool` |
| `num` | case over `s64` | Integer | `i64` |
| `text` | case over `string` | String | `String`, `PartyId`, `ContractId` |
| `items` | case over `list<scalar>` | homogeneous list | `Vec<T>`, `T` a scalar kind |
| `timestamp` | case over `s64` | temporal | `Timestamp` |

**Records are not a kind, and a payload field cannot be one.** Nothing nests (§5.2 below).
**`Option` is not a kind either.** `None` is absence, which the pilot chose knowingly
(§5.4).

**Two `PartyId` types exist, and they are not the same type.**
`altcanton_contract::PartyId` is the guest's, and `altcanton_model::PartyId` is the host's.
They convert at the boundary, exactly as `CodeRef` already does. Sharing one would put
`altcanton-model` into every guest, which §6.3 forbids.

**`Party` stops being `String`.** `altcanton-contract` declares `pub type Party = String`
today, and `Template::signatories` returns `Vec<Party>`. An author who typed a field as
`PartyId` could then not return it. So the alias becomes `PartyId`, the four
party-returning trait methods return `Vec<PartyId>`, and every contract's party field
changes with them. Without that the domain newtypes buy nothing.

**Payloads are flat, and this is the decision that simplifies everything else.** A field
name is one identifier. It carries no dot, because nothing nests. A `Vec` of scalars is one
`items` leaf, which Neo4j stores as one list property. A nested record and a `Vec` of
records are **compile errors**, and so is `Vec<Vec<i64>>` — which Neo4j could not store as
a property anyway.

Flat-only deletes the dotted-path convention, the all-digit array-index rule,
`MAX_ARRAY_INDEX`, and the requirement that a field name contain no dot. It also shrinks
the host's validation (§9) to three checks. The pilot took it on 2026-08-22, and the host spike
confirmed the saving. `FieldMap` is already `BTreeMap<String, Scalar>`, so the store passes
a payload straight through with no conversion at all.

**Nesting is refused, not deferred.** A contract that needs it splits into two templates.

### 5.3 What is excluded, and why

- **`f64`, `f32`** — no deterministic hashing, and a non-finite value vanishes silently.
  Now a compile error, which retires #36 by construction.
- **`u64`, `i128`, `usize`** — they can exceed `i64`. Today an oversized `u64` is a runtime
  lowering error. It becomes a compile error.
- **Decimal** — Neo4j has no decimal property type. Money becomes a **scaled integer**.
  This decides the July design's Open Point #5.
- **Maps** — not a property type, and dynamic keys break the dotted-path convention.
- **Bytes** — Neo4j has ByteArray, and no contract wants it.
- **Nested records, and `Vec` of records or of `Vec`s** — payloads are flat (§5.2).

### 5.4 `Option` stays, encoded by absence

`Option` is the only payload feature whose encoding depends on absence. Keeping it costs
nothing to implement and matches Daml's `Optional` in meaning. Daml-LF encodes `None`
explicitly, and a Neo4j property cannot hold null, so an explicit `None` would need a
marker property listing absent paths. The pilot chose absence and rejected the marker.

**The consequence, accepted by the pilot on 2026-08-22.** A missing property means either
`None` or a fault. A Cypher query that must tell them apart needs the template's shape to
interpret the absence. `docs/demo-cypher.md` gains the rule, so a reader querying the graph knows it (§13).

**Two shapes are therefore banned.** `Option<Option<T>>`, because `Some(None)` and `None`
are the same absence. `Vec<Option<T>>`, for the same reason and independently because a
Neo4j list's inner type cannot be nullable.

**`Option<Vec<T>>` is allowed**, and measured: `None` writes no property, `Some(vec![])`
writes an empty list property. The two stay distinguishable. §6.1's three tiers exist to
permit this while still banning `Vec<Vec<T>>`.

### 5.5 A payload carries its own identity

A payload is not a bare set of leaves. It names the type it came from.

```
variant scalar-leaf {
  boolean(bool),
  num(s64),
  text(string),
  timestamp(s64),             // microseconds since the Unix epoch, UTC
}

variant scalar {
  boolean(bool),
  num(s64),
  text(string),
  items(list<scalar-leaf>),
  timestamp(s64),
}

record leaf { path: string, val: scalar }

record payload {
  code: code-ref,             // the template's code ref, for a choice payload too
  choice: option<string>,     // set on a choice payload, absent on a template payload
  leaves: list<leaf>,
}
```

**This block builds.** It was compiled with `cargo component` at `9824086`, together with
three exports using it. `code-ref` is unchanged from today's `contract.wit`.

`items` cannot carry `scalar` itself, because that would make `scalar` recursive and WIT
rejects recursion (§4). `scalar-leaf` holds the four non-list cases, so a list stays one
level deep. A `Vec` of records or of `Vec`s uses indexed paths instead (§5.2), so nothing
deeper needs a list of lists.

A **template** payload carries that template's code ref. A **choice** payload carries its
**template's** code ref and the choice name. That identity is what the boundary checks
against, and what `Command::Exercise` carries so the interpreter can check a client's
command too (below).

`serde_json::Value` is the same type for every template, which is why a client can pair one
template's code ref with another's arguments and compile. A payload that says what it is
cannot be crossed.

**So the typed helpers hand every part to one constructor call.** `create_args` returns
`Result<(R, serde_json::Value), _>` today, and the caller assembles the two halves itself.
It instead takes a constructor and passes all the parts to it at once, derived from one `T`.

**The closure stays, and it is not decoration.** `altcanton-contract` is a **dev**-dependency
of `altcanton-execution`, so it cannot name `Command` or `CodeRef`. The caller has both
crates and supplies the constructor. #42 recorded the transposition hazard this shape
introduced and closed it by taking the constructor rather than two loose strings.

**That is what closes #44.** A client never holds a code ref and an argument set separately,
so it cannot pair one template's ref with another's values.

**`Command::Create` needs no assertion, and cannot have one.** It carries a `CodeRef`
beside a `FieldMap`, and a `FieldMap` holds no identity to check against. Nothing is lost,
because the parts are atomic where a client builds them.

**`Command::Exercise` gains a `code_ref`, and that is what closes #40.** Today it carries
`{ target, choice, arg }`, and the host resolves the target's own code ref to route the
call. A client meaning package B's `Transfer` silently gets package A's when both declare
one. The variant gains the choice's **template** code ref, and the interpreter rejects the
command when the resolved target disagrees. `exercise_args` supplies that identity, which is
why it passes the template's module and name beside the choice name.

## 6. The author surface

### 6.1 Two sealed traits

Three tiers, not two. Flat-only needs `Option<Vec<i64>>` to work while `Vec<Vec<i64>>`
does not. Two tiers cannot separate those, because whatever may sit inside an `Option` may
also sit inside a `Vec`.

- **`PayloadScalar`** — one leaf value. Implemented for `bool`, `i64`, `String`, `PartyId`,
  `ContractId` and `Timestamp`. **No struct implements it**, which is what makes a nested
  record a compile error.
- **`PayloadInner`** — may sit inside an `Option`. Every `PayloadScalar`, plus
  `Vec<T: PayloadScalar>`.
- **`PayloadField`** — may be a payload field. Every `PayloadInner`, plus
  `Option<T: PayloadInner>`.

The bans fall out of the tiers rather than from special cases. `Vec<Vec<i64>>` fails
because a `Vec` element must be a `PayloadScalar`. `Option<Option<T>>` and `Vec<Option<T>>`
fail because `Option` is a field only. A nested record fails because no struct is a
`PayloadScalar`.

**Each inner type carries both impls, emitted by a macro.** A blanket
`impl<T: PayloadInner> PayloadField for T` overlaps the `Option<T>` impl. Coherence does not
reason about sealing, so it cannot see that `Option<U>` is never a `PayloadInner`. The
spike hit this.

Both seal through a private supertrait, so an author cannot opt a type back in.
`#[diagnostic::on_unimplemented]` supplies the wording, and the pinned 1.97.1 toolchain
carries it.

### 6.2 A field-aware derive

The derive reads the struct's Rust field types and emits the leaves. It also emits, per
field, an assertion that the field's type implements `PayloadField`.

**The restriction has two layers, split by what each can see.**

The **bound** catches field types. It resolves aliases, which a macro reading tokens cannot
do, and the seal makes it unavoidable.

The **derive's own syntactic check** catches two shapes a leaf list cannot carry: a tuple
struct, whose fields have no names, and a generic struct, because a payload's identity is its
field names and types — a wire identity — and a type parameter has no wire meaning. Both are
sound syntactically, because the derive sees its own item. A unit struct and a fieldless struct
are both legal and emit no leaves.

**The public traits change with it.** `Template` and `Choice` require
`Serialize + DeserializeOwned` today. Those supertraits become the payload traits, so an
author's struct no longer needs serde derives to be a payload. That is a change to an
author-facing interface, and `docs/contract-language.md` records it.

### 6.3 The guest shares no Rust crate with the host

`wit-bindgen` generates the guest's `leaf`, `scalar` and `payload` types from the WIT, and
the host keeps its own. The two agree through the WIT contract, exactly as `code-ref` does
today through `to_wit`.

So `altcanton-contract` still needs **no** dependency on `altcanton-model`. The constraint
that shaped PR #43 holds unchanged, and no shared crate is introduced.

**But a hand-written conversion sits between the two sides.** `altcanton-contract` cannot
name `crate::bindings`, so it owns its own `Payload`, `Leaf`, `Scalar` and `ScalarLeaf`, and
the `guest!` expansion converts. That is the same reason `CodeRef` is built inside the
expansion today rather than passed through. The spike measured the conversion at about 90
lines, and every guest binary carries a copy.

## 7. The boundary

`crates/altcanton-execution/wit/contract.wit` holds **14 occurrences of `list<u8>` across
9 lines**, and **every one of them becomes typed**. Twelve carry a payload:

- `create.args`, and `fetch`'s return, which is the target's arguments;
- `exercise.arg` on the import;
- `contract-arg` and `choice-arg` on `exercise-choice`, `controllers` and
  `choice-observers`;
- `contract-arg` on `signatories`, `observers` and `precond`.

The other two are the returns of `exercise` and `exercise-choice`, which carry a choice's
**result**. They become a **leaf list**: `result<list<leaf>, string>`.

### 7.0 The choice result is typed too

A result is not a payload. It is never stored, never hashed, and never crosses the Layer 3
wire; only the guest that made the nested call consumes it. So it needs no code ref and no
identity. It still gets a type, because the pilot rejected leaving any byte channel
untyped.

**Every result in the repo is one of two things.** Measured across every choice in
`example-contracts` and `adversarial-guests` on 2026-08-22: some return `Ok(Vec::new())`,
and the rest return a contract id as raw string bytes. None uses JSON today.

`Choice` gains an associated type:

```rust
pub trait Choice: ToPayload {
    type Tpl: Template;
    type Result: ChoiceResult;
    fn exercise(self, l: &dyn Ledger, tpl: Self::Tpl) -> Result<Self::Result, String>;
}
```

`ChoiceResult` is implemented for `()`, which emits an empty leaf list, and for a fixed
list of field types, each emitting **one leaf named `result`**. Naming it here matters: two
implementations that picked different names would not interoperate. The derive also emits
`ChoiceResult` for the struct it processes, so a result may carry more than one value.

It cannot be blanket-implemented for every `PayloadField`, because that impl would overlap
the `()` one and coherence cannot prove `()` is not a `PayloadField`. So `type Result = ()`
and `type Result = ContractId` both work with no wrapper struct, which covers every choice
in the repo.

**A leaf list rather than `option<scalar>`**, because it reuses the payload vocabulary and
leaves room for a result with more than one value. That costs nothing today and avoids a
second WIT change later.

**This is a change to the public `Choice` trait**, so `docs/contract-language.md` records
it (§13).

**Every export keeps its explicit `code: code-ref` parameter**, and the host asserts that
it agrees with the payload's own. A choice payload is checked twice: its `code` against the
export's `code`, and its `choice` against the export's `choice` parameter.

**The rule is exports only.** The host spike found that `create` is an **import**, and it
drops its code-ref parameter. On an export the host resolved a code ref independently, so
the two can disagree and the check catches it. On the `create` import the payload is the
only thing naming the template, so a second parameter would invent a disagreement rather
than detect one. The redundancy is deliberate. A host wiring bug then
surfaces at the boundary rather than inside contract code. `consuming` takes no payload, so
it needs the parameter regardless, and keeping it everywhere leaves one uniform world.

### 7.1 The guest dispatch surface changes with the world

`guest!` generates seven functions whose signatures carry payload bytes today:
`exercise_choice`, `controllers`, `choice_observers`, `signatories`, `observers`,
`precond`, and the `Ledger` impl. Each takes `Vec<u8>` and becomes the typed payload.

**The `Ledger` trait changes too.** `create`, `fetch` and `exercise` in
`crates/altcanton-contract/src/lib.rs` carry `&[u8]` and `Vec<u8>`. That is an
author-facing interface, and `docs/contract-language.md` records the change (§13).

**Two stand-in `bindings` modules mirror the WIT by hand, and both must move with it.**
`crates/altcanton-contract/src/bindings.rs` lets `guest!` be exercised without
`cargo component`, and `crates/altcanton-contract/tests/ui/support/bindings.rs` serves the
`trybuild` cases. Its own doc comment says the fixture rebuild is what catches drift, so a
stale stand-in compiles green and fails only inside a real guest.

**The five guards and the `trybuild` cases need a pass.** The guards check names and type
identity rather than payload types, so they should survive unchanged. "Should" is a
prediction, and the spike checks it.

## 8. Where the change lands

| Crate or directory | Change |
|---|---|
| `altcanton-execution/wit` | all 14 `list<u8>` positions become typed: 12 payloads, and 2 result returns as leaf lists (§7) |
| `altcanton-contract` | the derive replaces `encode`/`decode`; the three sealed traits and `ChoiceResult`; `Choice` gains `type Result`; the `Ledger` trait; `guest!`'s seven dispatch functions; both stand-in `bindings` modules; `serde_json` drops |
| `altcanton-contract-macros` | the field-aware derive and its tuple-struct rejection |
| `altcanton-model` | `lower` and `to_json` deleted; `Scalar` gains `Timestamp`; `canonical_bytes` gains a tag; the transaction tree loses its serde derives; `ids.rs` tests rewritten |
| `altcanton-proto` | the codec's argument conversion becomes structural; `Value` gains a timestamp variant |
| `altcanton-store` | `scalar_to_bolt` gains temporal via chrono; `reads.rs` stops rebuilding JSON; `RESERVED_CREATED` becomes load-bearing |
| `altcanton-view` | `write_props` stops lowering; `RESERVED` becomes load-bearing |
| `altcanton-execution` | `ResolvedContract.arguments` becomes a `FieldMap`; `Command::Exercise` gains `code_ref` and its check |
| `altcanton-participant` | `demo_layer3.rs` builds payloads through the helpers; `tests/apply_loop.rs`. The six guide `.cypher` files read no payload property, so they do not change |
| `altcanton-testkit` | builds payloads for the suites |
| `example-contracts`, `adversarial-guests` | party fields become `PartyId`; every choice declares `type Result`; new hostile-guest probes |
| `docs` | `contract-language.md` and `demo-cypher.md` (§13) |

## 9. Flattening moves into the guest, so the host must validate

Today the **host** flattens. `write_props` and `commit.rs` call `lower` on JSON the guest
supplied, so every field map is well-formed by construction. `flatten` builds every path,
a `BTreeMap` makes duplicates impossible, and no path is empty.

Under this design the **guest** emits leaves, and a guest is untrusted wasm. The host
therefore validates what arrives. Flat-only keeps that list short — the spike implemented
it in about 20 lines:

- **No empty name.**
- **No dot in a name.** Payloads are flat, so a dotted name is a malformed one.
- **No duplicate name.** A guest can emit one name twice; `lower` could not.
- **No reserved key.** `RESERVED` in `altcanton-view/src/pipeline.rs` and
  `RESERVED_CREATED` in `altcanton-store/src/commit.rs` already reject a payload key that
  collides with a structural property. Those checks stop being belt-and-braces and become
  the only guard.

**This is a real shift in what the host trusts**, and it is the price of moving the typed
value to the guest side. The alternative keeps flattening in the host. That means the guest
sends bytes the host parses, which is the opaque boundary requirement 1 rejects.

The two reserved lists are a second duplication beside `scalar_to_bolt`. §19's open point 4
carries both.

## 10. What gets deleted

The deletions land with the code that replaces them. Two live payload representations could
diverge silently, which is issue #41's shape.

| Deleted | Lines | Why it existed |
|---|---|---|
| `lower`, `flatten`, `scalar_of`, `is_scalar`, `join` | 59 | JSON to field map |
| `to_json`, `insert`, `as_index`, `scalar_to_json`, `MAX_ARRAY_INDEX` | 50 | field map to JSON |
| `LoweringError`, its `Display` and its `Error` impl | 17 | its two variants become compile errors |

Eight production call sites go with them: `builder.rs`, `codec.rs` twice, `pipeline.rs`
twice, `commit.rs` twice, and `reads.rs`.

**Three things become infallible, which the spike found rather than this spec.** Encoding
was fallible only because lowering could reject a float or an oversized integer, and the
payload traits now reject both at compile time. So `codec::encode`, `codec::encode_bytes`
and `codec::action_to_proto` lose their `Result`, and so does `builder::record_create`.
**Minting a contract id can no longer fail.**

**Three deletions matter more than their line count.**

**The all-digit-segment convention.** `as_index` decides that `items.0` is an array index
because the segment is all digits. Flat-only removes the question entirely: a field name is
one identifier, so the host parses nothing.

**`MAX_ARRAY_INDEX`.** It stops a dotted key like `{"9999999999": 1}` from allocating ten
billion nulls. When the type drives inversion, no supplied string decides an allocation.

**The round-trip obligation.** The July design calls "reads must reconstruct the exact JSON
the guest serialized" load-bearing. Leaf-list equality replaces it, which is structural
rather than two conversions agreeing.

**`serde_json` should leave the guests.** It is a direct dependency of `altcanton-contract`, and every
guest depends on that crate by path. So all six fixtures compile it in today, at 185K to
202K each. The spike measured it for one guest: **196,168 bytes to 104,356**, a 46.8% cut. The other
five are predicted from that, not measured.

**The prediction has no escape left.** An earlier draft noted that a choice result was
author-chosen bytes, so an author could keep `serde_json` in the binary through it. §7.0
types the result channel too, so no byte channel survives and no author can.

`canonical_bytes` stays, the `RESERVED` collision check stays, and the rule that a field
name contains no dot stays, because paths remain property keys.

## 11. Storage and the temporal kind

`Timestamp` is an `i64` of **microseconds** since the Unix epoch, UTC by construction. An
`i64` of nanoseconds spans only 1678 to 2262. Micros span roughly ±292,000 years.

Guests never touch chrono, which matters because a guest compiles to wasm.
`altcanton-store` converts to `BoltDateTime` at offset zero, so Cypher gets a native
temporal to compare.

**Three hazards, each needing a test rather than a paragraph.**

**Zone.** `BoltDateTime` carries `tz_offset_seconds`. One instant at two offsets is one
instant and two byte strings. Writes always use offset zero, and reads normalize before
converting.

**Precision.** Neo4j DateTime carries nanoseconds. A node written by anything other than
alt-canton may hold sub-microsecond precision. A read rejects a non-zero remainder rather
than truncating in silence.

**Issue #16.** neo4rs 0.8.0 mis-decodes Bolt tiny negative integers as 240 to 255, which is
why `applied_seq` stores a next-expected value. A timestamp in the sixteen seconds before
the epoch has a seconds field in that range.

`scalar_to_bolt` exists twice, in `altcanton-store/src/commit.rs` and
`altcanton-view/src/pipeline.rs`, and both gain the temporal case. §19's open point 4
carries the duplication.

## 12. Content-addressed identity

`canonical_bytes` gains a type tag for `timestamp`, so **contract ids change**. That is free
today. Every `docker run` in the `justfile` uses `--rm` with no volume, so nothing persists
between runs.

The hashing shape does not otherwise change. `PartyId` and `String` both hash as `text`, and that is
safe. A template fixes its own field types, so kinds never vary within one template.
Across templates, the code ref differs.

## 13. Documentation

Both of this repo's documentation triggers fire, so both documents change.

- **`docs/contract-language.md`** — the `altcanton-contract` trait surface changes. It covers
  the derive, the three sealed traits, and every banned field type with its reason. It also covers `Choice`'s new `type Result` and `ChoiceResult`, and the `Ledger`
  trait's new signatures. It covers the removal of the `Serialize + DeserializeOwned`
  supertraits, the constructor form of `create_args` and `exercise_args`, and the
  scaled-integer rule for money.
- **`docs/demo-cypher.md`** — the store schema changes. It covers the temporal property,
  and the rule that a missing property means `None` or a fault (§5.4).

## 14. What this closes

| Item | How |
|---|---|
| Open Point #4 (July) | flat-only removes nested records, so an empty one cannot arise; `Option` stays by decision |
| Open Point #5 (July) | Decimal dies; money is a scaled integer |
| #36 | `f64` is a compile error, so a non-finite float is unreachable |
| #40 | `Command::Exercise` carries the choice's template code ref, and the interpreter checks it against the resolved target |
| #44 | a payload carries its code ref, so the halves cannot be crossed |
| 3c | unblocked; its `Arguments` message becomes the typed payload |

## 15. Staging

**Both spikes have run**, on branch `spike/payload-encoding`. `SPIKE-FINDINGS.md` covers
the guest half and `SPIKE-HOST-FINDINGS.md` the host half.

1. The derive survives a real guest, and all three bans fire there with their wording.
2. The fixture falls 46.8%, from 196,168 bytes to 104,356.
3. The guest half is about 390 hand-written lines across 7 files, plus one regenerated
   `bindings.rs` per guest.
4. **Every library in the workspace compiles with `lower` and `to_json` deleted.** The host
   half is 258 insertions against 267 deletions across 25 files, a net deletion.

**Stage 2 is the expensive one, not stage 3.** That inverts what this spec assumed. The
hand-written stand-in `bindings.rs` and `altcanton-contract`'s whole test module ride with
the WIT change, at about 108 error sites. The host half is smaller and deletes more.

**Neither spike ran a test.** The suite cannot run until the example guests are converted
and the fixtures rebuilt. So "it holds together" is proven and "it works" is not.

**Then ordered pull requests**, each deleting the JSON path it replaces:

1. **Traits and derive** — about 180 lines, plus a `trybuild` case per rejection.
2. **WIT, `guest!`, the stand-in bindings and the examples** — about 210 hand-written
   lines. It also regenerates six bindings files, rebuilds six fixtures, and rewrites
   `altcanton-contract`'s test module. **The largest stage.**
3. **Host, store and view** — about 260 lines across six crates, net negative. This is
   where `lower` and `to_json` die.
4. **Test and example conversion** — 17 value-carrying payload sites plus the demo. A
   further 43 empty ones convert mechanically.

## 16. Success criteria

1. A contract compiles only with allowed field types, and every ban has a `trybuild` case.
2. A payload survives guest to store to guest with leaf-list equality.
3. `Some(None)` becomes a compile error rather than silent corruption.
4. `lower` and `to_json` are gone, and the net line count falls.
5. The six fixtures rebuild, and the `serde_json` shrink is measured and recorded.
6. `just demo-layer3-up` runs and passes, with `exercise_args(&Archive)` working.
7. #36, #40 and #44 close, and July's Open Points #4 and #5 close.
10. A choice result crosses the boundary as a typed leaf list, and `type Result = ()` and
    `type Result = ContractId` both compile.
11. The transaction tree carries no serde derive, and the suite still passes.
8. The host rejects every §9 malformation from a hostile guest, each with its own test.
9. `docs/contract-language.md` and `docs/demo-cypher.md` both match the tree (§13).

## 17. Testing

**Every assertion must be shown to fail before it is trusted.** A test that cannot fail
proves nothing.

- **`trybuild` cases**, one per rejection. The list is `f64`, an alias to `f64`, `u64`,
  a map, `Option<Option<T>>`, `Vec<Option<T>>`, `Vec<Vec<T>>`, a nested record, and a tuple
  struct. One more case attempts a downstream impl, to prove the seal holds.
- **Round-trip property test** over a generated value space, covering every kind, nesting,
  empty lists, `None`, and a record inside a list.
- **Temporal**: offset normalization, sub-microsecond rejection, and a pre-epoch timestamp
  against issue #16.
- **Identity**: a crossed create and a crossed exercise both fail, and the message blames
  the submitter rather than the defining package. #44 measured today's wrong message.
- **Conformance** re-interpretation over a decoded transaction, which is the case 3d needs.
  It fails today for every unit-struct choice, so it is also the regression test for the bug
  that prompted this work.
- **Identity agreement**: the boundary rejects a payload whose code ref disagrees with the
  export's `code` parameter. A command naming the wrong template is rejected before any wasm
  call, which is the #40 case. The interpreter rejects a `Command::Create` whose two halves
  disagree. Both assertions are new, in §5.5 and §7.
- **Contract id vectors**: `crates/altcanton-model/src/ids.rs:198` pins a literal hash that
  a new type tag changes. Its test helper at line 91 calls `lower`, which this work
  deletes, so those tests are rewritten rather than re-pinned.
- **A hostile guest**, in `adversarial-guests/probes`, for each §9 check: a duplicate
  path, an empty path, an empty segment, a leading dot, and a reserved key. The harness
  exists for exactly this, and these checks are the only guard once the host stops
  flattening.

## 18. Non-goals

- Sub-project 3c itself. This unblocks it and stops there.
- The mediator, the confirmation protocol, contract keys.
- Decimals, maps, bytes, and any kind not in §5.2.
- A result carrying an identity. A result is not a payload, so it needs no code ref (§7.0).
- Changing the transaction tree, validation, authorization or projection.
- A canonical blob beside the Neo4j properties. The pilot rejected it (§5.2).

## 19. Open points

### 19.1 Decisions for the pilot

Two, and only two.

1. **Do the two duplications converge in this work, or not?** `scalar_to_bolt` exists in
   `altcanton-store/src/commit.rs` and `altcanton-view/src/pipeline.rs`, and the reserved-key
   lists exist as `RESERVED_CREATED` and `RESERVED` in the same two files. This work touches
   all four. Converging them is a refactor beyond the change itself, so it is a scope call.
   `altcanton-view` already depends on `altcanton-store`, so converging is cheap.
2. **Does the parent decision get its own GitHub issue?** The deferred payload encoding
   lives in two design documents and has no issue. Issue #36 is one symptom of it. An issue
   would make the closure visible; the merged spec may be enough on its own.

### 19.2 Decided here, and cheap to reverse

Recorded so nobody re-opens them by accident, and so the pilot can veto any of them.

- **`num` accepts `i64` only**, not `i32` or `u32`. Daml has one integer type, and one
  numeric type in payloads is clearer for an author than three. One trait impl either way.
- **The derive is `#[derive(Payload)]`**, re-exported under its own name. An earlier draft
  aliased it to avoid a clash with the `Payload` struct; there is no clash, because a derive
  lives in the macro namespace and a struct in the type namespace. serde ships trait
  `Serialize` beside derive `Serialize` the same way. All three sealed traits live in
  `altcanton-contract`, the only possible home, because a guest must see them.
- **A single bad field produces three diagnostics**, and this design accepts that. They come
  from the field assertion, the write path and the read path, and the `trybuild` cases pin
  all three. An earlier draft of this section claimed the derive suppresses the
  redundant two; it does not, and no task ever implemented it — the claim was written from
  a spike measurement and never checked against the derive. The first diagnostic names the
  offending type, which is the one an author reads.
  **A follow-up worth measuring:** moving the bounds onto the `impl` itself as a
  `where` clause may collapse them to one per bad field, because the body's uses would then
  be satisfied by the clause. That is unverified, and changing it after the `.stderr` files
  land costs a full regenerate-and-re-read of every one.

### 19.3 Named, not scoped

- **Structural transaction equality** is July's Open Point #6. Conformance comparison over
  typed leaves may settle it as a side effect. This spec does not scope it.
- **Whether a test round-trips a transaction** is unverified, so the removal of the tree's
  serde derives (§1.1) is proven for libraries only.
- **Whether `FieldMap` still needs serde derives.** The spike added them only because the
  transaction tree derived them. With the tree's derives gone, `altcanton-model` may need no
  serde beyond `PartyId`, `CodeRef`, `Seed` and `NonEmpty`. Check it while implementing.
