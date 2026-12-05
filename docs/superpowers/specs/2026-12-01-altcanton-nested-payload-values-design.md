# Nested payload values

**Goal:** a contract argument, a choice argument and a choice result can hold a nested value:
records, variants, enums, optionals, lists, maps, numerics, dates, parties and contract ids, nested
to any depth up to a limit. The flat rule, "payloads do not nest", goes.

alt-canton has no Daml-LF: its contracts are Rust compiled to WebAssembly, and its values are its
own `Value` type (V1). Daml-LF appears in this document only as the reference the kinds are taken
from, so that a Canton value maps onto an alt-canton value one to one, and so that
canton-event-graph-syncer and alt-canton can store the same shapes (V7).

**Status:** built. György approved it on 2026-12-02 (#218), and all seven stages merged: N1 and N2
in #233, N3 in #234, N4 and N5 in #259, N6 in #271, and N7, the docs and the order book example in
`market`, in the PR that wrote this line. The design was read at `fd1df82` (main), and the code has
moved on since, so read it as the record of a decision. György decided on 2026-12-01 that payloads
must nest. This document decides how.

**Sources.**

- Daml-LF's value type: `community/daml-lf/transaction/src/main/scala/com/digitalasset/daml/lf/value/Value.scala`
  in digital-asset/canton at `3694e3f`, read 2026-12-01. `Value.MAXIMUM_NESTING` is 100 there.
- Canton's value hash: `community/daml-lf/transaction/.../lf/crypto/Hash.scala` at the same commit,
  read 2026-12-01, `LegacyBuilder.addTypedValue` and `UpgradeFriendlyBuilderUnsafe.addTypedValue`.
- PR #215 (contract guarantees design), sections D5 and D6, and PR #217 (safety fixes), which
  changes `wire.rs`, `pipeline.rs` and adds `limits.rs`.
- The 2026-08-22 payload encoding design, whose §3 requirement 2 still binds: adding a contract
  package recompiles nothing in the host or the participant.

## 1. Why the flat rule exists, and why it can go

A payload today is a `FieldMap`: a `BTreeMap<String, Scalar>`, where `Scalar` is `Int`, `Bool`,
`Str`, `Timestamp`, or a `List` of those (`fieldmap.rs`). Three things hold it flat.

1. **The store.** Neo4j properties hold scalars and arrays of scalars, and nothing else. That was
   the original reason. SurrealDB (#208) stores nested objects and arrays, so this reason is gone.
2. **WIT.** WIT has no recursive types, so `contract.wit` splits `scalar` from `scalar-leaf` and a
   list cannot hold a list. This reason is still real, and §5 works around it.
3. **Every layer copied the rule.** The derive's sealed traits, `wire.rs`'s dot rule, the proto
   `ValueList`, `pipeline.rs`'s nested-list check and `scalar_to_value` each refuse nesting, so
   that the five agree.

**The words "a Neo4j list cannot hold null" survive in one place only**: the code block at line 205
of `docs/superpowers/plans/2026-08-22-altcanton-payload-encoding.md`, a historical plan. The live
diagnostic in `payload.rs` already reads "a payload list cannot hold an absent element". That
reason is itself an artifact of the flat encoding, where `None` is an absent leaf. Stage N5 (§11)
removes the rule, the diagnostic and the compile-fail cases that pin it. The plan stays as written,
because it records what was decided then.

## 2. What Daml-LF's value is, and what this design takes from it

`Value.scala` at `3694e3f` lists these kinds: `ValueUnit`, `ValueBool`, `ValueInt64`,
`ValueNumeric`, `ValueText`, `ValueTimestamp`, `ValueDate`, `ValueParty`, `ValueContractId`,
`ValueList`, `ValueOptional`, `ValueTextMap`, `ValueGenMap`, `ValueRecord`, `ValueVariant`,
`ValueEnum`, and the newer `ValueUint256`. It caps nesting at `MAXIMUM_NESTING = 100`, "to be able to
reliably implement stack safe programs", and asks every encoder and decoder to check it.

**Canton's value hash is type-directed.** `LegacyBuilder.addTypedValue` hashes a record as its field
values in order, with no field names, and a variant as its constructor name and value. Its own
comment says this is collision resistant only "given two Daml values of the same ground type".
Canton can do that because every participant has the package and knows the type.

**alt-canton's host does not know the type.** The 2026-08-22 design's requirement 2 keeps every
package's types out of the host. So the encoding here must be **self-describing**: each value
carries a kind tag, and a record carries its field names. That is a deliberate difference from
Canton, and its reason is this project's own requirement, not Canton's code.

## 3. Decisions with recommended defaults

### V1. The value type (`altcanton-model::value`)

`Scalar` becomes `Value`:

```rust
pub enum Value {
    Unit,
    Bool(bool),
    Int64(i64),
    Numeric(Numeric),          // scale 0..=37, |mantissa| < 10^38, as Daml
    Text(String),
    Timestamp(i64),            // micros since the epoch, UTC, as today
    Date(i32),                 // days since the epoch
    Party(String),
    ContractId(String),
    List(Vec<Value>),
    Optional(Option<Box<Value>>),
    TextMap(BTreeMap<String, Value>),
    GenMap(Vec<(Value, Value)>),   // sorted by canonical key bytes, no duplicate keys
    Record(BTreeMap<Name, Value>),
    Variant(Name, Box<Value>),
    Enum(Name),
}
```

`FieldMap` stays as the name of a **top-level record**: `FieldMap(BTreeMap<String, Value>)`. Every
signature that takes a payload keeps its type, so the churn stays in the code that reads leaves.

- **`Party` and `ContractId` become kinds of their own.** Today both are `Str`. Distinct kinds let
  the host find every contract id inside a payload, which the store uses (V7) and Canton's checks
  need. A party is no longer confusable with text in the hash either.
- **`Uint256` is left out.** It is new in Daml, Canton's own legacy hash refuses it, and no contract
  here needs it.
- **A record's fields are sorted by name, not kept in declaration order.** Daml records are
  positional, but this record carries names, so the order adds nothing the names do not. Sorting
  keeps today's property that leaf order never reaches the hash (`leaf_order_does_not_reach_the_field_map`).
- **A record value carries no type name.** Daml's carries an optional `tycon`. Here only the
  top-level payload names its type, through its code ref. Two nested record types with equal fields
  encode alike, which is safe because the top-level type fixes the schema below it.
- **`Optional` is explicit.** Today `None` is an absent leaf, which is why `Option<Option<T>>` and
  `Vec<Option<T>>` are banned. With an explicit kind, both become ordinary values.

*Recommended: all sixteen kinds, as above.* Question V-Q1.

### V2. The canonical encoding (`altcanton-model::canon`)

One tag byte per kind, then a fixed-width body or a length- or count-framed one, recursively.

| Tag | Kind | Body |
|---|---|---|
| `0x01` | Int64 | 8 bytes big-endian |
| `0x02` | Bool | 1 byte, 0 or 1 |
| `0x03` | Text | u32 length, UTF-8 |
| `0x04` | List | u32 count, then each item |
| `0x05` | Timestamp | 8 bytes big-endian |
| `0x06` | Unit | nothing |
| `0x07` | Numeric | 1 byte scale, 16 bytes big-endian two's-complement mantissa |
| `0x08` | Date | 4 bytes big-endian |
| `0x09` | Party | u32 length, UTF-8 |
| `0x0A` | ContractId | u32 length, UTF-8 |
| `0x0B` | Optional | `0x00`, or `0x01` then the value |
| `0x0C` | TextMap | u32 count, then (u32 length key, value) sorted by key bytes |
| `0x0D` | GenMap | u32 count, then (key, value) sorted by the key's encoding |
| `0x0E` | Record | u32 count, then (u32 length name, value) sorted by name bytes |
| `0x0F` | Variant | u32 length constructor, then the value |
| `0x10` | Enum | u32 length constructor |

A top-level payload encodes as today: u32 count, then (name, value) pairs, sorted. That is a
record's body without its tag.

- **The five existing kinds keep their tags**, `0x01` to `0x05`. A payload of only ints, bools,
  text, timestamps and lists should therefore keep its contract id, and
  `derive_contract_id_byte_format_is_pinned`, whose fixture is one int, should stay green
  unchanged. Stage N1 checks that rather than assuming it. Every payload with a party in it does
  change id, because a party moves from `0x03` to `0x09`. Nothing persists ids across a rebuild, so
  no migration is needed: the demos recreate their databases.
- **Every encoding is prefix-free.** Each starts with a tag, and each body is fixed-width or framed
  by a length or a count, so no encoding is a prefix of another and a concatenation splits one way
  only. That is the property the comment in Canton's `LegacyBuilder` asks of its own encoding, here
  made to hold across types instead of within one.
- **A `Numeric` keeps its scale.** `1.0` at scale 10 and `1.0` at scale 2 are different values, as
  in Daml, where the scale is part of the type.
- **The decoder is strict.** It rejects an unknown tag, trailing bytes, an unsorted or duplicate key,
  a bool byte other than 0 or 1, invalid UTF-8, a scale above 37, a mantissa of 10^38 or more, and
  anything past the limits in V3. Strictness is what makes `encode(decode(b)) == b` hold for every
  accepted `b`, which V8 relies on.
- **No version byte.** The domain separators in `ids.rs` and `hash.rs` already name what is hashed,
  and the tag sets of the old and new encodings agree wherever they overlap.

*Recommended: this table.* Question V-Q2.

### V3. Limits

Checked in one function, `altcanton_model::value::check_limits`, which every entry point calls.

| Limit | Value | Why |
|---|---|---|
| Nesting depth | 100 | Daml's `MAXIMUM_NESTING`. It also bounds the recursion of every encoder, decoder and converter. |
| Canonical size of one payload | 1 MiB | Bounds the work a peer can force before any hash check. |
| Nodes in one payload | 100,000 | Bounds allocation independently of string length. |
| A field name or constructor | Daml identifier, `[A-Za-z_][A-Za-z0-9_]*`, at most 1,000 bytes | Replaces today's "no empty name, no dot". |

- **A TextMap key is data, not a name**, so any UTF-8 is allowed, within the size limit.
- **The limits are deterministic**, so every participant agrees on what they refuse, the same reason
  #217's fuel and node budgets are.
- **The size and node limits are new numbers.** Canton bounds a whole request by a domain parameter,
  not a value. Making these domain parameters is possible later, with the topology ledger.

*Recommended: these four.* Question V-Q3.

### V4. Where the host validates

Every path a payload can arrive by gets the same check, `value::validate`: the limits, the name
rule, a timestamp and a date a SurrealDB datetime can hold, and the canonical order of every map.

| Path | Today | After |
|---|---|---|
| A guest's `create`, `exercise` or result | `wire.rs` `fieldmap_from_leaves` | `wire.rs` `value_from_wit`, then `validate` |
| A client command | `wire.rs` `check_field_map` | `validate` |
| A peer's transaction | `codec.rs` `proto_to_args`, then `pipeline.rs` `check_payloads` | the strict decoder, which validates as it decodes |
| A stored contract read back | `script.rs` `value_to_scalar` | the strict decoder over the stored bytes (V7) |

- **`RESERVED_CREATED` keeps applying to the top-level names only.** A payload has been its own
  `create_arguments` object (#208, renamed in #230), so no name inside it can reach a structural field. The list stays
  as a policy, as its own comment argues, and a nested name is free.
- **The timestamp-in-a-list fix of #217 becomes a full walk.** #217 recurses into a list one level.
  `validate` walks the whole tree, so a datetime the store cannot hold is refused at any depth.

### V5. WIT: a value tree as an arena

WIT has no recursive types. Three ways around that:

- **(a) An arena.** A value is a list of nodes, and a compound node names its children by index.
  ```wit
  variant node {
    unit, boolean(bool), int64(s64), numeric(numeric), text(string), timestamp(s64),
    date(s32), party(string), contract-id(string),
    %list(list<u32>), optional(option<u32>), text-map(list<tuple<string, u32>>),
    gen-map(list<tuple<u32, u32>>), %record(list<tuple<string, u32>>),
    %variant(tuple<string, u32>), %enum(string),
  }
  record value { nodes: list<node> }   // the root is node 0
  ```
  The host checks that every child index is greater than its parent's, which rules out a cycle,
  and that every node but the root is named exactly once, which rules out sharing and orphans.
- **(b) Canonical bytes.** A value crosses as `list<u8>`, and the host decodes it with the strict
  decoder. The guest needs an encoder, in a new small crate both sides share, because
  `altcanton-contract` must never depend on `altcanton-model`.
- **(c) Host resources.** A guest builds a value through handle calls. One call per node.

**(a) is recommended.** It keeps the 2026-08-22 design's requirement 1, that the boundary carries
typed values rather than opaque bytes. (b) is cheaper to lift and is what Canton's own storage does,
so it is the fallback if measurement shows (a) costs too much.

**A choice's result becomes one value.** Today a result is a leaf list with a reserved `result`
name for a bare type (`RESULT_LEAF`). With nesting, `exercise` returns `result<value, string>`, and
`RESULT_LEAF`, `ChoiceResult`'s per-type macro list and the `Option<Vec<T>>` special case go.

*Recommended: (a), and a result is one value.* Question V-Q4.

### V6. The author's side (`altcanton-contract`, `#[derive(Payload)]`, `guest!`)

The three sealed traits, `PayloadScalar`, `PayloadInner` and `PayloadField`, become one pair,
`ToValue` and `FromValue`.

| Rust | Value |
|---|---|
| `()`, `bool`, `Int`, `String` | Unit, Bool, Int64, Text |
| `Numeric<const S: u8>` (new) | Numeric at scale `S` |
| `Timestamp`, `Date` (new) | Timestamp, Date |
| `PartyId`, `ContractId` | Party, ContractId |
| `Vec<T>` | List |
| `Option<T>` | Optional |
| `BTreeMap<String, V>` | TextMap |
| `BTreeMap<K, V>`, any other `K` | GenMap |
| `(A, B)`, up to some arity | Record `{_1, _2}`, as Daml's tuples |
| a struct with `#[derive(Payload)]` | Record |
| an enum with only unit variants | Enum |
| any other enum | Variant; a struct variant carries a Record |

`Int` replaced `i64` as the payload integer in #227, and the derive refuses `i64`. `Numeric<S>`'s
arithmetic is checked in the same way, and a result whose mantissa leaves 38 digits traps whatever
the build profile says. The overflow guarantee design (O1, O-Q2, approved 2026-12-02) records why.

- **The map rows need no specialization.** A `MapKey` trait says whether a key is text, and
  `String`'s impl says yes.
- **Still refused:** `f32`, `f64`, `u64` and the other unsigned types, `HashMap` and `HashSet`. The
  `payload_float`, `payload_u64` and `payload_map` compile-fail cases stay, with their notes saying
  why: Daml has no such type, or the iteration order is not deterministic.
- **Generic nested types become legal.** `#[derive(Payload)] struct Pair<A, B>` is fine as a field,
  because the encoding carries no type name. A **template** stays non-generic, because its name is
  its wire identity, and the derive's `a_generic_payload_is_rejected...` test moves to the template
  macro.
- **The compile-fail cases that pin flatness go**: `payload_vec_of_vec`, `payload_vec_of_option`,
  `payload_nested_option` and `payload_nested_record` become passing round-trip tests.
- **The client-side twin stays.** `altcanton-contract` keeps its own `Value` enum, and
  `altcanton-model` converts from it, as `From<Vec<Leaf>> for FieldMap` does today.

*Recommended: this mapping.* Question V-Q5 asks about tuples and generics.

### V6a. #215's D6 in nested form: reject unknown fields

The derived `from_value` refuses an unknown field and a missing one, **at every level**, and an
unknown constructor in a variant or an enum. Because `Optional` is explicit (V1), a missing field is
always an error, even for an `Option` field. That closes the safety report's finding 4 for nested
values too.

Daml's smart contract upgrades let a newer type add trailing `Optional` fields, and read a missing
one as `None`. Canton's hash for that, `UpgradeFriendlyBuilderUnsafe`, is marked "do not use this
anymore as it has security limitations" (#32688 there). **Upgrades are out of scope**, so the strict
rule is the safe one now.

*Recommended: strict, built in this piece, because `from_value` is rewritten anyway.* Question V-Q6.

### V6b. #215's D5 in nested form: typed contract ids

`ContractId<T: Template>` is a field type anywhere in the tree: `Vec<ContractId<Iou>>`,
`Option<ContractId<Token>>`, a record field. The value kind stays one `ContractId(String)`, with no
template, so D5 changes only the author's side and the derive. `fetch` keeps its runtime template
check, as Daml does.

*Recommended: build it right after V6, as its own PR, because it touches every guest's source.*
Question V-Q7.

### V7. The SurrealDB layout

A stored payload must rebuild **exactly**, because a participant re-hashes what it reads back. A
natural SurrealDB value cannot carry that: a party, a contract id and text are all strings; a date
and a timestamp are both datetimes; `Some(None)` and `None` look alike; a GenMap key need not be a
string; and SurrealDB's `decimal`, which is `rust_decimal`, holds about 28 digits where Daml's
Numeric holds 38.

Three layouts:

- **(L1) Natural only, with kind tags where ambiguous.** Every value becomes `{k, v}` or similar.
  Exact, but a query has to unwrap every field.
- **(L2) Canonical bytes are the truth, and a natural projection sits beside them.** `created`
  holds `create_arguments_canon: bytes` and `create_arguments: object`, the syncer's field name
  since #230. Reads decode the bytes. The projection is
  for queries and the explorer, and may lose detail.
- **(L3) Bytes only.** Smallest, but the explorer and SurrealQL see nothing.

**(L2) is recommended.** It is what Canton does: its participant stores a contract instance as
serialized bytes, in `par_contracts.instance` (`community/common/src/main/resources/db/migration/canton/postgres/stable/V1_1__initial.sql`
at `3694e3f`, read 2026-12-01), and leaves JSON to separate query stores. The same goes for an exercise's
`choice_argument`, with `choice_argument_canon` beside it.

The projection is **the syncer's, exactly**. canton-event-graph-syncer already writes Daml values
into SurrealDB, and surrealdb-explorer reads both. `syncer/src/daml_value.rs` (`daml_to_value`, read at
`f9fc322` on 2026-12-02) maps them like this, and alt-canton's `value_to_surreal` follows it row
for row:

| Value | Stored as |
|---|---|
| Record, TextMap | object |
| List | array |
| GenMap | array of `{ key, value }` |
| Variant | `{ constructor, value }` |
| Enum | the constructor, as a string |
| Optional | the inner value, or `null` |
| Timestamp | datetime |
| Date | datetime at 00:00 UTC |
| Numeric | decimal, or a string if it can't parse |
| Int64, Bool | int, bool |
| Text, Party, ContractId | string |
| Unit | `{}` |

- **One shape for both sources.** A query or an explorer view written against one source reads the
  other. Where a row loses information (a party and text are both strings, `Some(None)` and `None`
  are both `null`), the canonical bytes keep it.
- **A contract id stays a string, not a record link.** A link would let SurrealQL follow it, but the
  syncer writes a string, and the two sources would then disagree. Making both write links is a
  later change to both, together.

- **`value_to_scalar` and its "a value no writer produced is an error" rule move to the decoder.**
  The projection is never read back.
- **`scalar_to_value` stays one function**, renamed `value_to_surreal`, still called by
  `altcanton-view`, so a new arm still goes in one place.

**What it means for surrealdb-explorer.** Read at `0e1f47e` (2026-12-01). The explorer has no
code for payloads. `graph/records.rs` turns each record into a node whose data is the whole record,
through `Value::into_json_value`, and `gui/sidebar.rs`'s `json_block` shows it pretty-printed. So:

- **Nested objects, arrays and `{ constructor, value }` pairs display as they are**, as nested
  JSON, exactly as the syncer's already do. No change is needed.
- **`create_arguments_canon` would be noise.** `into_json_value` writes bytes as an array of numbers, one
  per byte (`into_json.rs:97`), and pretty-printing puts each on its own line. A 2 KB payload would
  add 2,000 lines to the sidebar. **The fix is in the explorer**: summarize a `Value::Bytes` as
  `<N bytes>` in `records.rs` before the conversion. That helps every bytes field, such as the
  hashes alt-canton already stores. A side table for the bytes would also hide them, but it costs
  every read a second record.
- **The bytes summary is safe for the syncer.** The syncer stores one bytes field,
  `sync_state.acs_continuation_token` (`syncer/src/store.rs:600`). The explorer would show it as
  `<N bytes>` too, and the syncer reads it back through its own client, not through the explorer.
- **`saved_queries.rs` reads `create_arguments.owner`.** Since #230 alt-canton uses the syncer's
  field names, `create_arguments` and `choice_argument`, so the same saved query reads both sources,
  nested paths such as `create_arguments.order.price` included.
- **Nothing else in the explorer changes.** It needs no alt-canton-specific code.

*Recommended: L2 and this projection.* Question V-Q8.

### V8. The wire (`altcanton-proto`)

- **(a) Canonical bytes.** `Create.arguments` and `Exercise.argument` become `bytes` fields holding
  the canonical encoding. The codec decodes them strictly, so a peer's bytes are validated and are
  already the bytes the hash needs.
- **(b) Recursive messages.** `Value` gains a message per kind. prost refuses a message nested
  deeper than 100 levels unless built with `no-recursion-limit` (`RECURSION_LIMIT`, `lib.rs:30` in
  prost 0.14.4, the version `Cargo.lock` pins), and each value level costs at least
  two message levels, on top of the levels the transaction tree already uses. A depth-100 value
  would not decode.

**(a) is recommended.** The project's own rule about bytes holds: a dropped singular `bytes` field
decodes as empty, and the strict decoder refuses empty bytes, because a top-level payload has at
least its 4-byte count. So the field defends itself, as `hash_of` does for hashes.

*Recommended: (a).* Question V-Q9.

## 4. Costs, for Canton-size ledgers

Performance measurement is paused until this language work lands, so these are expectations to
measure, not measurements.

- **Hashing.** One payload is canonicalized for its contract id, for every view hash that covers
  it, by `seeds` when a participant re-derives ids, and by the mediator's recomputation. Today each
  pass re-encodes the `FieldMap`. With V8 (a), a decoded payload arrives as bytes. Carrying those
  bytes beside the value, so each payload is encoded once per process, is a cheap follow-up. The
  scale benchmarks should measure encoding per KB before deciding.
- **Store size.** L2 roughly doubles a payload's stored size, once as bytes and once as the
  projection. For a ledger dominated by small payloads, structural fields and edges dominate
  anyway. The bytes can move to a side table later if they matter.
- **The WIT arena.** Lifting a `list<node>` allocates per string and per child list. If it shows up
  in the benchmarks, V5 (b) is the fallback.
- **Validation.** One walk per payload per entry point, bounded by V3. The strict decoder validates
  as it decodes, so a peer's payload costs one pass, not two.
- **Indexes.** The projection lets SurrealDB index a nested path, such as
  `DEFINE INDEX … FIELDS create_arguments.owner`, which a flat layout already allowed and a bytes-only one
  would not.

## 5. What this does not change

- Contract-id derivation keeps its inputs and its domain separator. Only the bytes inside change.
- The transaction tree, the view tree, and the confirmation protocol keep their shapes. A view hash
  covers payloads through `put_field_map`, whose signature stays.
- Authorization (#214), code identity (issue #37), and multi-host parties (#211) are untouched.
- An exercise's result is still not part of the transaction tree. Daml's exercise node carries one.
  Adding it is a separate question.

## 6. Order against the open PRs

- **After #217.** It changes `wire.rs`'s `check_value` and `pipeline.rs`'s `check_payloads`, which
  V4 replaces, and it rebuilds every fixture. Building on top of it avoids rewriting the same
  functions twice.
- **With #215.** D5 and D6 are decided here in nested form, V6a and V6b. D1, D2 and D4 are
  independent of this design. If #215's D2 (`no_std` guests) lands first, `altcanton-contract`'s new
  `Value` must use `alloc` collections only, which the design above already does.
- **#203 (the docs book)** describes flat payloads. Its payload chapter is updated in stage N7.

## 7. Staged build plan

Each stage is one PR, green on the five local suite groups, with a CHANGELOG entry naming crates,
defect and measurement.

1. **N1, the model.** `Value`, `Numeric`, the canonical encoder, the strict decoder, `check_limits`,
   `validate`. Tests: every kind has its own tag; prefix-freeness over every pair of kinds; each
   decoder rejection; an int-only payload keeps its old bytes. Host-side only: the WIT and the
   guests stay flat, and `wire.rs` maps flat leaves into the `Value` subset.
2. **N2, the wire.** `bytes` payload fields, the codec, `participant_wire.rs`. `pipeline.rs`'s
   `check_payloads` becomes a call to `validate`.
3. **N3, the store.** `create_arguments_canon`, `choice_argument_canon` and the projection, reads through the decoder. The
   explorer's bytes summary (V7) lands in that repository first.
4. **N4, WIT and `wire.rs`.** The arena, `value_from_wit` and `value_to_wit`, a choice result as one
   value.
5. **N5, the author's side.** `ToValue` and `FromValue`, the derive for structs and enums, D6
   strictness, `guest!`'s conversion, the compile-fail cases (§V6), the stale diagnostics. Every
   guest rebuilt, and the fixtures move.
6. **N6, D5.** `ContractId<T>`.
7. **N7, docs and an example.** A contract that uses a nested record and a variant, for instance an
   order book in `market`. CLAUDE.md loses "Payloads do not nest", and `docs/contract-language.md`,
   the payload encoding design's status line and #203's chapter follow.

N1 to N3 could be one PR, since none of them changes a guest. N4 and N5 must be one, because the
WIT change breaks every guest until the derive follows.

### Sabotage rows to write and run

- The decoder's sort check, removed: a test that feeds unsorted keys must redden. Without it, two
  byte strings decode to one value and the hash is not canonical.
- The depth limit, `>` flipped to `>=`: the boundary test at exactly 100 must redden.
- The arena's child-greater-than-parent check, removed: the cycle test must redden.
- The arena's named-once check, removed: the shared-node test must redden, and one other test must
  not be the only thing that catches it.
- `Optional`'s `0x00`/`0x01` byte, dropped: `Some(Unit)` and `None` must still differ, or a test
  must redden.

## 8. Questions for György

- **V-Q1.** The value kinds: all of Daml-LF's except `Uint256`, with party and contract id as kinds
  of their own? *Recommended: yes.*
- **V-Q2.** The canonical encoding keeps today's five tags, so an int-and-text payload keeps its
  contract id, and parties change id. Acceptable? *Recommended: yes. Nothing persists ids.*
- **V-Q3.** Limits: depth 100 as in Daml, 1 MiB and 100,000 nodes per payload, Daml identifiers for
  names. *Recommended: yes; domain parameters later, if needed.*
- **V-Q4.** WIT: an arena of nodes (typed) rather than canonical bytes (faster, opaque), and a
  choice result as one value. *Recommended: arena, and one value.*
- **V-Q5.** Tuples as records `{_1, _2}`, and generic nested types such as `Pair<A, B>`, allowed?
  *Recommended: yes to both; templates stay non-generic.*
- **V-Q6.** D6 in nested form: an unknown or missing field is refused at every level, with no
  upgrade-style defaulting. *Recommended: yes, in this piece.*
- **V-Q7.** D5 in nested form: `ContractId<T>` anywhere in the tree, built as the PR right after the
  derive. *Recommended: yes.*
- **V-Q8.** Store: canonical bytes as the truth plus a natural projection for queries and the
  explorer, shaped exactly as the syncer shapes Daml values. *Recommended: yes.*
- **V-Q9.** Wire: payloads as canonical bytes in the proto, rather than recursive messages.
  *Recommended: bytes.*
- **V-Q10.** Order: after #217 merges, before #215's D1/D2/D4 build or alongside it.
  *Recommended: after #217; independent of D1/D2/D4.*
