# The payload encoding — typed values across the WIT boundary

**Date:** 2026-08-22
**Branch:** `design/payload-encoding`
**Baseline:** `main` at `9824086`, the merge of PR #46. Every code reference and every
measurement below was taken at that commit.

## 1. Purpose

alt-canton carries contract payloads as opaque JSON across the WIT boundary. The
2026-07-11 boundary design records that as a deliberate divergence from Daml-LF, with the
canonical encoding **deferred**. This spec takes that deferred decision.

A payload becomes a **typed value**. The guest emits it, the host stores it, the hash
consumes it, and the Layer 3 wire carries it. JSON leaves the payload path entirely.

## 2. Why now

`docs/contract-language.md` states the trigger. A new payload **read** path is the signal
to act, and a sub-project that adds one settles the encoding first.

Layer 3 sub-project 3c adds one. Its submission service reads a command's arguments off the
wire and rebuilds what contract code deserializes. 3c is blocked until this lands. §14 item
5 was checked against the same rule and passed, because serializing is a write path.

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

**One limit follows.** A contract-specific type error can only be a runtime error in the
host. The goal is a checked, precise error at a defined point, before contract code runs.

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
the typed helpers.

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

**The deletion is larger than the addition.** `crates/altcanton-model/src/fieldmap.rs`
holds 166 lines of production code, and tests begin at line 167. The two JSON inversion
halves are **109 of those 166**.

## 5. The model

### 5.1 Five kinds, capped at what a Neo4j property holds

Neo4j constrains this, and the pilot chose to be constrained by it rather than to store a
canonical blob beside the properties.

| Kind | WIT | Neo4j property | Rust types |
|---|---|---|---|
| `boolean` | `bool` | Boolean | `bool` |
| `num` | `s64` | Integer | `i64`, `i32`, `u32` |
| `text` | `string` | String | `String`, `PartyId`, `ContractId` |
| `items` | `list<scalar>` | homogeneous list | `Vec<T>`, `T` a scalar kind |
| `timestamp` | `s64` | temporal | `Timestamp` |

**Records are not a kind.** They flatten to dotted paths, as today. **`Option` is not a
kind.** `None` is absence, which the pilot chose knowingly (§5.3).

### 5.2 What is excluded, and why

- **`f64`, `f32`** — no deterministic hashing, and a non-finite value vanishes silently.
  Now a compile error, which retires #36 by construction.
- **`u64`, `i128`, `usize`** — they can exceed `i64`. Today an oversized `u64` is a runtime
  lowering error. It becomes a compile error.
- **Decimal** — Neo4j has no decimal property type. Money becomes a **scaled integer**.
  This decides the July design's Open Point #5.
- **Maps** — not a property type, and dynamic keys break the dotted-path convention.
- **Bytes** — Neo4j has ByteArray, and no contract wants it.

### 5.3 `Option` stays, encoded by absence

`Option` is the only payload feature whose encoding depends on absence. Keeping it costs
nothing to implement and matches Daml's `Optional` in meaning. Daml-LF encodes `None`
explicitly, and a Neo4j property cannot hold null, so an explicit `None` would need a
marker property listing absent paths. The pilot chose absence and rejected the marker.

**The consequence, recorded rather than hidden.** A missing property means either `None` or
a fault. A Cypher query that must tell them apart needs the template's shape to interpret
the absence.

**Two shapes are therefore banned.** `Option<Option<T>>`, because `Some(None)` and `None`
are the same absence. `Vec<Option<T>>`, for the same reason and independently because a
Neo4j list's inner type cannot be nullable.

### 5.4 A payload carries its own identity

A payload is not a bare set of leaves. It names the type it came from.

```
record payload { code: code-ref, choice: option<string>, leaves: list<leaf> }
```

A **template** payload carries that template's code ref. A **choice** payload carries its
**template's** code ref and the choice name. That is exactly what issue #40 says is
missing, and it closes #44's crossing hazard at the same point.

`serde_json::Value` is the same type for every template, which is why a client can pair one
template's code ref with another's arguments and compile. A payload that says what it is
cannot be crossed.

## 6. The author surface

### 6.1 Two sealed traits

- **`PayloadInner`** — may sit inside `Option` or `Vec`, and is never itself optional.
  Implemented for `bool`, `i64`, `i32`, `u32`, `String`, `PartyId`, `ContractId`,
  `Timestamp`, `Vec<T: PayloadInner>`, and every struct carrying the derive.
- **`PayloadField`** — may be a payload field. Implemented for every `PayloadInner`, and
  for `Option<T: PayloadInner>`.

Both seal through a private supertrait, so an author cannot opt a type back in.
`#[diagnostic::on_unimplemented]` supplies the wording, and the pinned 1.97.1 toolchain
carries it.

### 6.2 A field-aware derive

The derive reads the struct's Rust field types and emits the leaves. It also emits, per
field, an assertion that the field's type implements `PayloadField`.

**The restriction has two layers, split by what each can see.**

The **bound** catches field types. It resolves aliases, which a macro reading tokens cannot
do, and the seal makes it unavoidable.

The **derive's own syntactic check** catches the struct's shape: a unit struct, or a struct
with no fields. This one is sound syntactically, because the derive sees its own item.

### 6.3 The guest shares no Rust crate with the host

`wit-bindgen` generates the guest's `leaf`, `scalar` and `payload` types from the WIT, and
the host keeps its own. The two agree through the WIT contract, exactly as `code-ref` does
today through `to_wit`.

So `altcanton-contract` still needs **no** dependency on `altcanton-model`. The constraint
that shaped PR #43 holds unchanged, and no shared crate is introduced.

## 7. The boundary

`crates/altcanton-execution/wit/contract.wit` replaces `list<u8>` in six places with the
typed payload. `create`, `fetch` and `exercise` on the `ledger` import change with them.

**Every export keeps its explicit `code: code-ref` parameter**, and the host asserts that
it agrees with the payload's own. The redundancy is deliberate. A host wiring bug then
surfaces at the boundary rather than inside contract code. `consuming` takes no payload, so
it needs the parameter regardless, and keeping it everywhere leaves one uniform world.

## 8. What gets deleted

The deletions land with the code that replaces them. Two live payload representations could
diverge silently, which is issue #41's shape.

| Deleted | Lines | Why it existed |
|---|---|---|
| `lower`, `flatten`, `scalar_of`, `is_scalar`, `join` | 59 | JSON to field map |
| `to_json`, `insert`, `as_index`, `scalar_to_json`, `MAX_ARRAY_INDEX` | 50 | field map to JSON |
| `LoweringError` | 2 | its two variants become compile errors |

Eight production call sites go with them: `builder.rs`, `codec.rs` twice, `pipeline.rs`
twice, `commit.rs` twice, and `reads.rs`.

**Three deletions matter more than their line count.**

**The all-digit-segment convention.** `as_index` decides that `items.0` is an array index
because the segment is all digits. A typed derive knows `items` is a `Vec` from its
declared type. The convention exists only because inversion is type-blind.

**`MAX_ARRAY_INDEX`.** It stops a dotted key like `{"9999999999": 1}` from allocating ten
billion nulls. When the type drives inversion, no supplied string decides an allocation.

**The round-trip obligation.** The July design calls "reads must reconstruct the exact JSON
the guest serialized" load-bearing. Leaf-list equality replaces it, which is structural
rather than two conversions agreeing.

**`serde_json` should leave the guests.** It is a direct dependency of `altcanton-contract`, and every
guest depends on that crate by path. So all six fixtures compile it in today, at 185K to
202K each. That shrink is **predicted, not measured**, and the spike measures it.

`canonical_bytes` stays, the `RESERVED` collision check stays, and the rule that a field
name contains no dot stays, because paths remain property keys.

## 9. Storage and the temporal kind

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
`altcanton-view/src/pipeline.rs`. Both gain the temporal case, so they converge or the
duplication gets recorded with a reason.

## 10. Content-addressed identity

`canonical_bytes` gains a type tag for `timestamp`, so **contract ids change**. That is free
today. Every `docker run` in the `justfile` uses `--rm` with no volume, so nothing persists
between runs.

The hashing shape does not otherwise change. `PartyId` and `String` both hash as `text`, and that is
safe. A template fixes its own field types, so kinds never vary within one template.
Across templates, the code ref differs.

## 11. What this closes

| Item | How |
|---|---|
| Open Point #4 (July) | the empty-record case becomes a compile error; `Option` stays by decision |
| Open Point #5 (July) | Decimal dies; money is a scaled integer |
| #36 | `f64` is a compile error, so a non-finite float is unreachable |
| #40 | a choice payload carries its template's code ref and the choice name |
| #44 | a payload carries its code ref, so the halves cannot be crossed |
| 3c | unblocked; its `Arguments` message becomes the typed payload |

## 12. Staging

**A spike comes first**, in a throwaway worktree, against one example contract. It measures
three things this spec asserts or predicts:

1. Whether the derive survives a real guest. A green `cargo test -p altcanton-contract`
   does not prove it, because the `bindings` module there is a hand-written stand-in.
2. The fixture size change from dropping `serde_json`.
3. The real diff size, which decides the staging below.

**Then ordered pull requests**, each deleting the JSON path it replaces:

1. The sealed traits and the derive, with `trybuild` cases for every rejection.
2. The WIT world and the guest side, with the example contracts migrated.
3. The host, store and view.
4. The Layer 3 wire, and the deletions that remain.

The spike's diff measurement may change this split, and that is the point of running it.

## 13. Success criteria

1. A contract compiles only with allowed field types, and every ban has a `trybuild` case.
2. A payload survives guest to store to guest with leaf-list equality.
3. `Some(None)` becomes a compile error rather than silent corruption.
4. `lower` and `to_json` are gone, and the net line count falls.
5. The six fixtures rebuild, and the `serde_json` shrink is measured and recorded.
6. `just demo-layer3-up` runs and passes, with `exercise_args(&Archive)` working.
7. #36, #40 and #44 close, and July's Open Points #4 and #5 close.

## 14. Testing

**Every assertion must be shown to fail before it is trusted.** A test that cannot fail
proves nothing.

- **`trybuild` cases**, one per rejection. The list is `f64`, an alias to `f64`, `u64`,
  a map, `Option<Option<T>>`, `Vec<Option<T>>`, a unit struct, and a fieldless struct. One
  more case attempts a downstream impl, to prove the seal holds.
- **Round-trip property test** over a generated value space, covering every kind, nesting,
  empty lists, `None`, and a record inside a list.
- **Temporal**: offset normalization, sub-microsecond rejection, and a pre-epoch timestamp
  against issue #16.
- **Identity**: a crossed create and a crossed exercise both fail, and the message blames
  the submitter rather than the defining package. #44 measured today's wrong message.
- **Conformance** re-interpretation over a decoded transaction, which is the case 3d needs
  and the one that fails today for every unit-struct choice.

## 15. Non-goals

- Sub-project 3c itself. This unblocks it and stops there.
- The mediator, the confirmation protocol, contract keys.
- Decimals, maps, bytes, and any kind not in §5.1.
- Changing the transaction tree, validation, authorization or projection.
- A canonical blob beside the Neo4j properties. The pilot rejected it (§5.1).

## 16. Open points

1. **The spike's findings may change §12's staging.** That is why it runs first.
2. **`i32` and `u32` are proposed as conveniences**, since they always fit an `i64`.
   Restricting to `i64` alone is defensible and smaller.
3. **The derive's name, and where the two traits live.** `altcanton-contract` is the
   natural home, because a guest must see them.
4. **Whether `scalar_to_bolt`'s two copies converge.** This work touches both, so the
   duplication either ends or gets a recorded reason.
5. **Structural transaction equality** is July's Open Point #6, and conformance comparison
   over typed leaves may settle it as a side effect. It is not scoped here.
