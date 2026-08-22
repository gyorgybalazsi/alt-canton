# Handover — alt-canton, 2026-08-22 (PR 2 of the payload encoding, the boundary)

This branch is `feature/payload-boundary`, branched from `7311a81`, the merge of PR #48. It is
PR 2 of three for the typed payload encoding, and it is the first time any test runs against
that design end to end.

PR 1 added the vocabulary and nothing consumed it. This branch makes the whole boundary typed:
the WIT world, `guest!`, the host, the model, the protobuf codec, the store, the view, every
contract, and every payload site in the suite. It is atomic on purpose — the host's `bindgen!`
and every guest read the same `wit/` directory, so one edit to `wit/contract.wit` breaks both
sides in one commit.

## What this branch does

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
| `iou.wasm` | 189371 | 118249 |
| `market.wasm` | 197070 | 124208 |
| `probes.wasm` | 190761 | 116324 |
| `token.wasm` | 194692 | 123163 |

## Verified state of this branch

Measure the suite in five groups, never one command. Every row measured at `4502dde`.

| Group | This branch | `main` at `7311a81` |
|---|---|---|
| non-Docker workspace | **230 passed**, 0 failed, 0 ignored | 212, 0, 4 |
| `altcanton-store` | 13 passed | 13 |
| `altcanton-view` | 14 passed | 14 |
| `altcanton-ledger` | 6 passed | 6 |
| `just test-contracts` | 8 passed | 8 |
| `just lint` | exit 0, 6 warnings | the same 6 |

**The four ignored tests are gone**, and the non-Docker group gains 18. The store and view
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

## What this branch does not do

- **`docs/contract-language.md` is stale, and actively wrong.** It shows
  `Template: Serialize + DeserializeOwned`, `Result<Vec<u8>, String>` choice bodies, and
  `#[derive(Serialize, Deserialize)]` on every sample. A reader following it writes code that
  does not compile. The plan schedules documentation for PR 3, Task 14.
- **Issue #23's item 2 is untouched**, and an earlier draft of this file claimed otherwise. A peer
  can still send `CodeRef { module: "", name: "" }` and it decodes:
  `an_empty_module_and_name_decode_successfully` still passes. The new boundary's only
  `is_empty()` check is on a **leaf path**, and `check_agreement` compares a *caller's* claim
  against a *resolved* code ref — a received transaction reaches neither, because 3b does not
  re-interpret. Sub-project 3d still carries the verdict path that would close it.
- **No hostile guest probes the boundary yet.** PR 3, Task 13 adds one. Every check here is
  exercised by a well-behaved guest or by a unit test on the pure function.
- **Issues #39, #41 and #47 are untouched.**
- **Issue #36 is closed by this branch.** A non-finite float can no longer reach a payload:
  `f64` is not a `PayloadField`, neither `Scalar` enum has a float variant, and
  `tests/ui/payload_float.rs`, `payload_float_alias.rs` and `payload_map.rs` pin all three of
  its measured coercions as compile errors. Money is a scaled integer or a decimal string,
  which `docs/contract-language.md` states.

## What is left in the encoding project

- **PR 3** — hostile-guest probes, documentation, and the optional dedup of `scalar_to_bolt`
  and the reserved-key lists (spec §19.1 decision 1, still the pilot's).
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
  altcanton-contract --test compile_fail`, and **read the diff**. On this branch every change was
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
- **An unchanged hash has two causes**, and this branch hit the second one. Read the build log
  before reading the hash.
- **A comparison needs a control.** The forced-rebuild A/B counted `Creating component` lines
  precisely so "identical" could mean something.
- **Never append a command after the one being measured.**
- **State a measured number with the commit it was measured at.**
