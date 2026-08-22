# Handover — alt-canton, 2026-08-22 (the payload boundary, merged)

**PR #49 is merged.** `main` is at `21723a2`, and its tree is exactly the one the five suites
below were run against. The branch `feature/payload-boundary` is deleted. This file describes
the work that landed, so read it as the state of `main` rather than as a branch in flight.

It was PR 2 of three for the typed payload encoding, and the first time any test ran against
that design end to end. PR 1 merged as #48.

PR 1 added the vocabulary and nothing consumed it. PR 2 makes the whole boundary typed:
the WIT world, `guest!`, the host, the model, the protobuf codec, the store, the view, every
contract, and every payload site in the suite. It is atomic on purpose — the host's `bindgen!`
and every guest read the same `wit/` directory, so one edit to `wit/contract.wit` breaks both
sides in one commit.

## What landed

1. **The WIT world carries typed payloads.** All 14 `list<u8>` positions become typed: 12
   payloads and 2 leaf-list returns. `create` drops its code-ref parameter, because it is an
   import and the payload is the only thing naming the template there.
2. **`altcanton-contract` types the author surface.** `Ledger`, `Template` and `Choice` carry
   payloads, and `Choice` gains an associated `Result`, so no byte channel is left.
3. **The model deletes the JSON machinery.** `lower`, `to_json` and `LoweringError` are gone,
   with 126 of `fieldmap.rs`'s 166 production lines. The tree loses its serde derives.
4. **The host validates what a guest sends**, and rejects a wrong-target command.
5. **Every contract moves to `#[derive(Payload)]`**, with `PartyId` and `ContractId` fields.
6. **Encoding becomes infallible** in the codec and the builder.

## The evidence that matters

**Every contract id in the demo is unchanged.** Ids are content-addressed from the payload, so
identical ids across a total rewrite of the payload representation mean the canonical bytes are
byte-identical:

| Contract | id |
|---|---|
| `Shared` | `4e894b13447621f98a02aad1c8d8c9629cacd3d20800c6ad987670f6d1110c61` |
| `Private` | `5355afb9b6b0…` |
| `Revealed` | `debdc0415b9a…` |

`ids.rs`'s pinned literal also passed untouched. The plan expected ids to change, because
`canonical_bytes` gains a timestamp tag; a new variant leaves `Int` at `0x01`, so every existing
payload encodes the same. Alice witnessed 4 of 5 transactions and bob 3 of 5, bob holds no
`Private`, and both rejected `seq=4`.

**Every `.wasm` fixture shrinks by about 38 percent**, because `serde_json` leaves the guests.
The guest library lock files lose `serde` and `serde_json` outright.

| Fixture | before | after |
|---|---|---|
| `counter.wasm` | 196038 | 120776 |
| `disclosure.wasm` | 208729 | 126497 |
| `iou.wasm` | 189371 | 118968 |
| `market.wasm` | 197070 | 124208 |
| `probes.wasm` | 190761 | 116324 |
| `token.wasm` | 194692 | 123163 |

## Verified state

Measure the suite in five groups, never one command. Every row measured at `main`, `21723a2`.

| Group | Now | `main` before the merge, `7311a81` |
|---|---|---|
| non-Docker workspace | **235 passed**, 0 failed, 0 ignored | 212, 0, 4 |
| `altcanton-store` | **15 passed** | 13 |
| `altcanton-view` | **19 passed** | 14 |
| `altcanton-ledger` | 6 passed | 6 |
| `just test-contracts` | 8 passed | 8 |
| `just lint` | exit 0, 7 warnings | the same 7, same files |

**The four ignored tests are gone**, and the non-Docker group gains 23. The store and view
suites need `-- --test-threads=3`.

## The plan was verified against the code first, and it carried eleven defects

The verification pass ran before any code was written. Three were blockers.

- **`adversarial-guests/probes` could not convert a payload at all.** The plan put the
  conversion inside `guest!`'s expansion as a private module, and `probes` hand-writes its
  dispatch table. `payload_bridge!` is now a public macro: `guest!` invokes it, and `probes`
  invokes it directly.
- **`Interpreter::reinterpret` had no code ref to give.** The plan added a non-optional
  `code_ref` to `Command::Exercise`, and an `Exercise` action records no template.
  `Option<CodeRef>` is the shape; `None` asserts nothing.
- **Nothing owned the `Vec<Leaf>` to `FieldMap` conversion.** `altcanton-model` now depends on
  `altcanton-contract`. The banned edge is the other direction, so no guest gains weight.

Two defects would have shipped silently:

- **A timestamp was lost on read-back.** The plan added a `Timestamp` arm to both
  `scalar_to_bolt` copies and never touched `bolt_to_scalar`, whose `_ => None` drops a
  `BoltDateTime`. **Disabling that arm makes the store round-trip test fail with the `at` leaf
  simply absent and no error** — measured, against real Neo4j.
- **`check_agreement`'s planned call site was a tautology.** The plan put it before each export,
  where the host builds the payload from the code ref it is passing as `code`. It now runs where
  the two sides have independent sources: `Host::exercise`, and `run_exercise` for a client
  command.

The rest were wrong counts: eleven choices not nine, eight lint crates not seven, about 185
`json!` sites not 60, five tests not three.

## Review found five more defects, and four came from this work

The plan verification ran before the code. A review pass ran after it, and the split matters:
verification reads a document, review executes the thing.

- **A timestamp outside chrono's range was silently rewritten to the Unix epoch.** Both
  `scalar_to_bolt` copies did it. A contract holding `Timestamp(i64::MAX)` committed, and the
  store held `1970-01-01` — a different value from the one its content-addressed id was hashed
  from. Mine, and the exact antipattern `leaf_to_wit` documents two files away.
- **A peer's nested list stopped the node.** `proto_to_scalar` recurses into `ValueList`, and
  removing `lower` from the commit path removed the flattening. Neo4j answers
  `Collections containing collections can not be stored in properties`, that is a
  `StoreError`, and a store error stops the node.
- **A peer's empty field name stopped the node**, with
  `Neo.ClientError.Schema.TokenNameError`. This one predates the work.
- **A peer's repeated field name silently overwrote**, because the field map is a `BTreeMap`.
- **`ac::fetch::<T>` decoded another template's contract without noticing.** `Iou` decodes
  cleanly from a `Token`, because `Token` has every field `Iou` needs and the extra one is
  ignored. Measured: `FetchAndFlag` fetched a `token#Token`, took its `amount: 999`, and
  created an `iou#Iou` carrying it. Not new — serde ignored unknown fields the same way — but
  newly *fixable*, because a payload now carries its own code ref.

**Three of them are one pattern: identity present, and nobody looks at it.** The first was
`Host::exercise` (plan verification), the second `Command::Exercise`, the third `fetch`. When
this design hands you two independent names for the same thing, compare them. The identity
sweep is now complete — every place a payload's identity crosses has been checked, and the
two that correctly do *not* compare are recorded below.

**Two places deliberately do not check, and both have a reason.** `create` is an import, so
the payload is the only source and a second one would invent a disagreement rather than
detect one. An **export** receives a payload the host built from the code ref it is passing
as `code`, so comparing them compares a value with itself — that was the plan's tautology.

## Evidence the tests can fail

**Every boundary check was proved able to fail, one at a time**, with the source restored and
confirmed byte-identical afterwards. Each sabotage turns exactly its own tests red:

| Sabotage | red |
|---|---|
| remove the duplicate-name check | `a_duplicate_name_is_rejected_and_named` |
| remove the dot check | `a_dotted_name_is_rejected_because_payloads_are_flat` |
| remove the empty-name check | `an_empty_name_is_rejected` |
| make the code-ref half of `check_agreement` always agree | the pure test **and** the end-to-end command test |
| make the choice half always agree | `a_claim_naming_another_choice_is_rejected` |
| disable `bolt_to_scalar`'s `DateTime` arm | `resolve_contract_reconstructs_the_payload_including_a_timestamp` |
| restore the timestamp epoch substitution | the store's range test **and** the view's reject test |
| disable `fetch`'s identity check | `fetching_another_templates_contract_is_rejected_and_names_both` |

**Every one of those has a control that stays green**, so each says the check rejects
something specific rather than everything: `a_representable_timestamp_still_applies`,
`a_flat_list_still_applies`, `two_distinct_field_names_still_decode`, and
`fetching_the_expected_template_still_reads_its_fields`.

**`just sabotage` produces the table below. Re-run it whenever you add a test; do not edit a
cell.** The two `?` sabotages are gone: `leaves()` is total, so neither helper returns a
`Result` any more. Two leaf sabotages replace them, because the leaves are what the `Result`
used to carry.

| Sabotage | `altcanton-contract` | `altcanton-execution` | `altcanton-model` | `altcanton-participant` |
|---|---|---|---|---|
| Hand `T::NAME`, `T::MODULE` to the constructor in `create_args` | 2 red: `create_args_hands_the_module_the_name_and_the_leaves_to_the_constructor_in_order`, `each_helper_reads_its_own_traits_name_on_a_type_implementing_both` | 1 red: `a_client_builds_a_create_command_from_the_template_type` | 0 | no test names a helper |
| Discard the template's leaves in `create_args` | 1 red: `create_args_hands_the_module_the_name_and_the_leaves_to_the_constructor_in_order` | 1 red: `a_client_builds_a_create_command_from_the_template_type` | 0 | no test names a helper |
| Discard the choice's leaves in `exercise_args` | 1 red: `exercise_args_passes_the_templates_key_beside_the_choices_own_name` | 1 red: `a_client_builds_an_exercise_command_from_the_choice_type` | 0 | no test names a helper |
| Pass the choice's own name where `exercise_args` owes the template's | 2 red: `each_helper_reads_its_own_traits_name_on_a_type_implementing_both`, `exercise_args_passes_the_templates_key_beside_the_choices_own_name` | 2 red: `a_choice_aimed_at_another_packages_contract_is_rejected`, `a_client_builds_an_exercise_command_from_the_choice_type` | 0 | no test names a helper |
| Pass the template's name where `exercise_args` owes its module | 2 red: `each_helper_reads_its_own_traits_name_on_a_type_implementing_both`, `exercise_args_passes_the_templates_key_beside_the_choices_own_name` | 2 red: `a_choice_aimed_at_another_packages_contract_is_rejected`, `a_client_builds_an_exercise_command_from_the_choice_type` | 0 | no test names a helper |

**`altcanton-model` joined the table by discovery**, because `fieldmap.rs`'s rustdoc names
`create_args`. Its `0` is honest — measured, nothing red — but it is a doc mention rather than a
helper call, and the recipe's grep cannot tell the two apart.

## What this work does not do

- **`docs/contract-language.md`'s code samples and its four wrong sections are fixed**, so a
  reader who follows it writes code that compiles. The deeper prose PR 3, Task 14 owns is
  untouched.
- **Issue #23's item 2 is untouched**, and an earlier draft of this file claimed otherwise. A peer
  can still send `CodeRef { module: "", name: "" }` and it decodes:
  `an_empty_module_and_name_decode_successfully` still passes. The new boundary's only
  `is_empty()` check is on a **leaf path**, and `check_agreement` compares a *caller's* claim
  against a *resolved* code ref — a received transaction reaches neither, because 3b does not
  re-interpret. Sub-project 3d still carries the verdict path that would close it.
- **No hostile guest probes the boundary yet.** PR 3, Task 13 adds one. Every check here is
  exercised by a well-behaved guest or by a unit test on the pure function.
- **Issues #39, #41 and #47 are untouched.**
- **The wire enforces two of the three leaf-name rules, not three.** A dotted name from a peer
  is accepted, because Neo4j stores a dotted property name without complaint — measured. That
  is a deliberate line: flatness is a rule about what a *guest* may build, and tightening the
  wire past a measured harm is a protocol change rather than a bug fix.
- **Issue #36 is closed.** A non-finite float can no longer reach a payload:
  `f64` is not a `PayloadField`, neither `Scalar` enum has a float variant, and
  `tests/ui/payload_float.rs`, `payload_float_alias.rs` and `payload_map.rs` pin all three of
  its measured coercions as compile errors. Money is a scaled integer or a decimal string,
  which `docs/contract-language.md` states.

## What is left in the encoding project

- **PR 3** — hostile-guest probes, documentation, and the optional dedup of `scalar_to_bolt`
  and the reserved-key lists (spec §19.1 decision 1, still the pilot's). Both copies of
  `scalar_to_bolt` now carry a `Timestamp` arm and a nested-list rejection, so a dedup has two
  more reasons and one more risk: they must not drift apart before it happens.
- **Issue #50, filed while PR #49 was in review**: `leaf` and `path` name a tree the payload no
  longer has, and the host says *field* where the guest says *leaf*. **It is sequenced behind
  issue #30 on purpose.** A WIT rename rebuilds six committed `.wasm` fixtures, and a fixture
  diff means nothing while the build embeds an absolute path. Do not start the rename first.
- Then **3c** (`feature/layer3-3c-submission-service`, spec written, marked blocked), then **3d**.

## Repo facts worth knowing before you touch anything

- **No CI exists**, and **Copilot review is unavailable** on this repo. Every quality claim rests
  on a local run whose output you paste.
- **The build is reproducible at one path.** A forced rebuild of all six fixtures, with six
  `Creating component` lines proving it ran, produced identical bytes. **An unchanged hash has
  two causes** — a second `just build-contracts` with no source change printed *zero* of those
  lines and the hashes matched, which measured nothing.
- **`altcanton-contract` is a path dependency of every guest**, so editing it moves fixtures for
  guests whose own source never changed. Adding `From<&str> for PartyId` moved all six.
- **Keep `rust-src` out of the components list.** Issue #30 carries the measurement.
- **Never run `cargo clippy --fix` on `altcanton-contract`.** It rewrites `guest!`'s
  `crate::bindings` to `$crate::bindings`, which breaks every guest.
- **A green `cargo test -p altcanton-contract` does not prove the macro compiles in a guest.**
  Only `just build-contracts` catches drift from wit-bindgen's real output.
- **`guest!`'s rejections are tested.** `crates/altcanton-contract/tests/ui/` holds one case per
  rejection, all sharing one `#[test]`. Regenerate with `TRYBUILD=overwrite cargo test -p
  altcanton-contract --test compile_fail`, and **read the diff**. In PR #49 every change was
  a line-number shift: no message changed and no case gained a second error, which is what says
  each case still isolates its own guard.
- **`#[derive(Payload)]` implements `ToPayload` *and* `ChoiceResult`**, and both declare
  `from_leaves`. A bare `T::from_leaves` is an E0034 ambiguity on every derived type. Qualify it.
- **The two `scalar_to_bolt` copies are still duplicated**, and they differ in style. Both gained
  a `Timestamp` arm. Spec §19.1 decision 1 covers the dedup.
- **`cargo fmt --all --check` is not a gate.** Never reformat an existing line, and write a new
  line in the style of the file it joins.

## The measurement discipline that keeps paying

- **Verify the plan against the code before executing it.** This plan had six verification passes
  behind it and still carried eleven defects, three of them blockers that would have stopped the
  build outright.
- **A conceded gap needs a disposition.** Every one of those eleven became a decision or a fix,
  and the three that changed the design were the pilot's call, not mine.
- **A test that cannot fail proves nothing, so prove it fails.** The timestamp read arm is the
  case worth remembering: with it disabled the leaf vanishes and *nothing errors*.
- **An unchanged hash has two causes**, and PR #49 hit the second one. Read the build log
  before reading the hash.
- **A comparison needs a control.** The forced-rebuild A/B counted `Creating component` lines
  precisely so "identical" could mean something.
- **Never append a command after the one being measured.**
- **State a measured number with the commit it was measured at.**
- **Sum a suite's counts with a pattern anchored to the whole line.** `awk -F'[ ;]' '{p+=$4}'`
  over `cargo test` output read 17 where the suite had 19, because a crate runs several
  targets and the field split is not stable across their result lines. Use
  `grep -oE '^test result: ok\. [0-9]+ passed'`. A test count that is quietly low looks
  exactly like tests that were lost.
- **Run one Docker suite at a time.** Running `altcanton-view` and `altcanton-store` back to
  back left containers piled up, and three store tests failed with
  `WaitContainer(StartupTimeout)`. They pass when the store runs alone. That is the flake this
  file already records, and it reads like a code failure if you do not know it.
