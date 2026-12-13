# What the proofs prove

Tests check the inputs someone thought of, and property tests check a random sample. A few of alt-canton's guarantees are worth more than that: an amount must never wrap around, one value must have one hash, and a peer must not be able to crash a node with a timestamp. For those we use **formal verification**: a tool that checks a property for *every* input, and either proves it or hands back an input that breaks it. This chapter says which tool we use, why, what it proves today, and, as carefully, what it does not.

> **The short answer.** We use [Kani](https://github.com/model-checking/kani), a model checker for Rust. A proof is an ordinary Rust function that asks for arbitrary inputs and asserts a property. Kani shows that no input breaks the assertion, up to a stated bound on loops and lengths, or prints one that does. Seventeen proofs cover contract arithmetic, the ledger time check, the length-prefixed byte convention and a payload numeric's bounds. `just verify` runs them, and CI runs them on every pull request.

## How a model checker differs from a test

A test runs the code on one input. A model checker translates the code into a logical formula over *all* inputs at once, and asks a SAT solver whether any assignment makes an assertion false. If none does, the property holds for every input; if one does, the solver's assignment is the counterexample. For a function of two `i64`s that is all 2¹²⁸ pairs, which no test suite could run.

The price is the **bound**. A loop or a recursion is unrolled a fixed number of times, and a vector has a maximum length. Within the bound, the result is a proof. Beyond it, Kani proves nothing, though it does check that the bound was enough for the inputs it allowed: a loop that would run longer than its unwinding is itself reported as a failure, so a proof cannot pass by silently cutting the code short.

A proof looks like a test:

```rust
#[kani::proof]
fn int_add_sub_neg_abs_are_exact_or_refused() {
    let (a, b): (i64, i64) = (kani::any(), kani::any());
    let (x, y) = (Int::new(a), Int::new(b));
    assert_eq!(x.checked_add(y).map(Int::get), exact(a as i128 + b as i128));
    // ...
}
```

`kani::any()` stands for every value of the type. `exact` returns the result when it fits an `i64` and `None` otherwise, computed in `i128`, which cannot overflow for two `i64`s. The proof says `checked_add` answers exactly when the true sum fits, and then answers the true sum.

## Why Kani

We compared the practical options for a Rust code base.

| Tool | What it proves | What it costs | Verdict |
|---|---|---|---|
| **Kani** (AWS; CBMC underneath) | A property of real Rust code, for every input within a bound | Proofs are Rust functions beside the code, behind `#[cfg(kani)]`; no change to the code itself | **Adopted** |
| Verus, Creusot, Prusti | Unbounded properties, with pre- and postconditions on functions | Specifications in their own dialect on every function a proof touches, kept up as the code changes | Too costly for a code base that changes daily |
| TLA+, Isabelle/HOL | Properties of a *model*: a protocol, or a ledger semantics | A second description of the system, which can drift from the code | Right for the protocol; a later step (below) |
| proptest (already used) | Nothing for certain; finds bugs in random samples | Cheap | Kept beside Kani |

**How this relates to Canton.** Digital Asset's own formal work is in Isabelle/HOL: Canton's transaction trees modelled as authenticated data structures (Lochbihler and Marić, [FMBC 2020](https://drops.dagstuhl.de/entities/document/10.4230/OASIcs.FMBC.2020.6), with the theories in the [Archive of Formal Proofs](https://isa-afp.org/entries/ADS_Functor.html)), and a formalisation of the Daml ledger model. That work proves the *model* sound. It says nothing about whether an implementation follows the model. Kani works on the other side of that line: it checks that this Rust code keeps the properties the model takes for granted, such as an encoding that is injective, or arithmetic that fails rather than wraps. The two complement each other, and neither replaces the other.

## What is proven

The proofs live in a `proofs.rs` module in each of three crates, compiled only under `cargo kani`. A normal build, test or clippy run never sees them.

### Contract arithmetic never wraps

The overflow guarantee design (O1) promises that a contract's `Int`, `Numeric`, `Timestamp`, `Date` and `Duration` arithmetic fails on overflow, whatever the build profile, as Daml's does. `crates/altcanton-contract/src/proofs.rs` proves, **for every input, with no bound** (a `Numeric` proof runs at one scale, as its row says):

| Proof | Property |
|---|---|
| `int_add_sub_neg_abs_are_exact_or_refused`, `int_mul_is_exact_or_refused` | `checked_add`, `checked_sub`, `checked_mul`, `checked_neg` and `checked_abs` answer exactly when the true result fits an `i64`, and then answer it. |
| `int_div_rem_refuse_only_zero_and_min_by_minus_one` | Division and remainder refuse a zero divisor and `i64::MIN / -1`, and nothing else. |
| `timestamp_is_built_only_in_range` | A `Timestamp` exists only inside the range a store can hold. |
| `timestamp_add_stays_storable_and_exact`, `timestamp_sub_stays_storable_and_exact`, `timestamp_since_is_exact_or_refused` | Adding or subtracting a `Duration`, or taking the span between two times, is exact or refused, and never leaves the range. |
| `every_date_has_a_storable_midnight` | `Date::midnight` multiplies unchecked; this proves it may, because every `Date` has a midnight that is a storable `Timestamp`. Adding days stays in range. |
| `duration_units_are_exact_or_refused`, `duration_minutes_and_hours_are_exact_or_refused` | Every `Duration::checked_from_*` unit constructor refuses exactly the counts whose microseconds overflow. |
| `duration_arithmetic_is_exact_or_refused` | `Duration` addition, subtraction and negation are exact or refused. |
| `numeric_operations_keep_the_bound` | At scale 10, a `Numeric` holds `\|mantissa\| < 10³⁸` when built and after every addition, subtraction and negation, and each answers exactly when the true result does. The scale does not enter these operations. |
| `numeric_mul_int_is_exact_or_refused` | At scale 10, `checked_mul_int` keeps the bound and is exact or refused. Here the checked multiply carries the guarantee: a wrapped product can land back inside the bound. |
| `numeric_from_int_is_exact_or_refused` | `Numeric::checked_from_int` is exact or refused at scale 0 and at scale 37, where only −9 to 9 fit. |

The first run of `numeric_operations_keep_the_bound` failed, and usefully so. Its draft assumed that two mantissas below 10³⁸ always add without overflowing an `i128`, whose ends are about ±1.7 × 10³⁸. They do not: 9 × 10³⁷ + 9 × 10³⁷ overflows. The library was right and the proof's own reference was wrong, and a test with hand-picked inputs would not have shown it. A later run settled a related question: replacing the library's `i128::checked_add` with a wrapping add leaves the proof green, because a wrapped sum of two in-bound mantissas lands far outside ±10³⁸ and the bound check refuses it. The checked add is defence in depth, and the proof says so rather than our guess.

### The ledger time check

`check_ledger_time` (the ledger time design, L5) runs on a time a peer sent, so it must never panic, and it must be exactly Canton's two-sided rule. `crates/altcanton-validation/src/proofs.rs` proves, **for every `i64` ledger time, record time and tolerance**, that its rule accepts exactly when `|ledger time − record time| ≤ tolerance`, the distance computed in `i128`, and that a negative tolerance accepts nothing. The proof covers `ledger_time_within`, the check's rule without its error message: formatting three numbers into the message made the solver's formula too large to finish.

### The byte convention under every hash

Every hash in alt-canton is over bytes that `altcanton_model::canon` writes, and a variable-length field carries a four-byte length before it. That prefix is what stops `("a", "b#c")` and `("a#b", "c")` from hashing alike. `length_prefixed_fields_are_injective` proves that two different pairs of fields never produce the same bytes, **for every field of up to four bytes**.

### A payload numeric's bounds

A `Numeric` in a payload must have a scale of at most 37 and a mantissa below 10³⁸ in absolute value, as Daml's does. `a_numeric_is_built_only_inside_its_bounds` proves, **for every `i128` mantissa and every scale**, that `altcanton_model::value::Numeric::new` builds one exactly then. Its fields are private, so every numeric the host holds passed this check, including `i128::MIN`, whose absolute value does not fit an `i128`.

## What is not proven

A proof is only as wide as its statement. These are outside every proof here:

- **Anything beyond a bound.** The byte convention is proven for fields of up to four bytes. The length prefix's argument does not depend on the length, but the proof does not say so.
- **The strict decoder.** We set out to prove that `value::decode_value` never panics and that anything it accepts re-encodes to the bytes it read, so that one value has one encoding and one hash. Kani could not finish it: the decoder, the encoder and the validator each recurse through every kind, and the validator's date check runs chrono's calendar arithmetic, so even nine bytes after a fixed first byte grew past 4 GB in five minutes. The unit tests in `value.rs` still check it on chosen inputs: a round trip of every kind, and a refusal of each non-canonical form. [Issue #475](https://github.com/gyorgybalazsi/alt-canton/issues/475) proposes giving the recursion a depth parameter the solver can see, or proving the decoder with function contracts.
- **The protocol.** Nothing here proves that the confirmation protocol is safe, that the mediator decides correctly, that two participants agree, or anything about time, ordering, failures or concurrency. Those are properties of many processes, and they need a model of the protocol (TLA+ or Isabelle): [issue #477](https://github.com/gyorgybalazsi/alt-canton/issues/477).
- **Cryptography.** The proofs treat no hash or signature. That SHA-256 resists collisions, or that a signature cannot be forged, is assumed, as everywhere.
- **`Int::pow`.** `checked_pow` is `i64::checked_pow`, and its loop over the exponent has no proof.
- **The division quotient.** `int_div_rem_*` proves which divisions are refused, not the value of the quotient: a 64-bit division made the formula too large. Outside the refused cases the answer is `i64`'s own division, which cannot overflow there.
- **The tools themselves.** A proof trusts Kani's translation of Rust, the model of the standard library it ships, and CBMC. It also trusts that the code Kani checked is the code that runs: the guests are compiled for `wasm32` by a different compiler build than the one Kani uses.
- **Everything else.** The store, the gRPC services, the WASM host and the topology fold have no proofs yet.

## Running the proofs

Install Kani once, then run `just verify`, or `just verify <part of a proof's name>` for some of them:

```sh
cargo install --locked kani-verifier@0.68.0
cargo kani setup
just verify
just verify timestamp
```

The seventeen proofs take about six minutes: five take about a minute each, and the rest seconds. `cargo kani setup` downloads Kani's bundle into `~/.kani` and installs the nightly that version was built against; Kani builds into `target/kani` with it, so the repository's toolchain pin does not apply. CI's `kani proofs` job runs the same recipe on every pull request. It is not a required check yet: it is new, and a solver that slows down on a new runner image should not block a merge while that is looked into.

When a proof fails, Kani names the assertion. `cargo kani --harness <name> -Z concrete-playback --concrete-playback=print` prints the counterexample as a unit test you can run under a debugger.

**Writing a proof.** Put it in the crate's `proofs.rs`. Keep it small, because the formula grows with everything the function reaches: each `format!` and each recursion level costs a great deal, and splitting one proof into several, as the arithmetic proofs do, is often the difference between a second and an hour. Check that it can fail: break the code it guards and see it go red.

## What comes next

Three follow-up issues widen the coverage: [#475](https://github.com/gyorgybalazsi/alt-canton/issues/475) the strict decoder; [#476](https://github.com/gyorgybalazsi/alt-canton/issues/476) the arena's shape check, the in-flight lock registry, the ACS commitment's lattice hash (adding and removing a contract cancel out) and the topology fold's consent rule; and [#477](https://github.com/gyorgybalazsi/alt-canton/issues/477) a TLA+ model of the confirmation protocol, which is where Canton's own formal work points.
