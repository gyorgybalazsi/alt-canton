# Adversarial guests

These guest components exist to make a host guarantee fail. They are test fixtures for
`crates/altcanton-execution`, not examples to copy. The teaching examples live in
`example-contracts/`.

## Why the dispatch table is hand-written here

`example-contracts/` guests generate their table with `altcanton_contract::guest!`, which derives
every row from the `Template` and `Choice` types. That macro cannot express a wrong table, and a
wrong table is exactly what two of these probes are.

- **`Mute`** is a choice wired into `exercise_choice` and `consuming` but not into `controllers`,
  so that export falls through to an empty list. `crates/altcanton-execution/tests/error_kinds.rs`
  asserts the host rejects the exercise. A derived table cannot omit one row.
- **`Naughty`** is a row in `signatories` for a name that has no `Template` impl, and it calls a
  ledger import from a pure export. `crates/altcanton-execution/tests/purity.rs` asserts the host
  traps. The traits make this unreachable: only `Choice::exercise` receives a `&dyn Ledger`.

The other two probes would survive codegen. `Ticker` and its `Tick` choice are ordinary types, and
`Silent` is an ordinary template whose `signatories` body returns nothing. They stay here because
they share a crate with the two that cannot.

`observers` is also deliberately unwired; see the comment on it in `src/lib.rs`.

## Rebuilding

`just build-contracts` builds every guest and copies each artifact into
`crates/altcanton-execution/tests/fixtures/`.
