# Matching Daml's compile-time contract guarantees

2026-11-30, read at `b358a64` (main). Design only. Nothing here is built until György approves it.

## 1. The question, and the short answer

György asked whether alt-canton's contract language gives the same compile-time guarantees as Daml.

**Partly.** The declarations match, because the traits force them, and so does the payload's type
discipline. Determinism does not. Daml rules out the clock, randomness, I/O and floats in every
package a participant accepts. Here nothing rules them out, at compile time or at load time.

The design below closes that gap with two pieces that work as a pair:

- **A load-time admission check (D1).** This is the actual guarantee. It holds against a hostile
  package as well as an honest one.
- **A `no_std` contract SDK (D2).** This gives an honest author the same mistakes as compile errors.

## 2. What "compile time" means in Daml

Daml enforces its rules at two points.

1. **`damlc`** type-checks the source. The author sees the errors.
2. **The participant** decodes and type-checks every uploaded package's Daml-LF before it will run
   it. See the [Daml-LF spec](https://github.com/digital-asset/daml/blob/9f43ab95ac6aa1be9134b7f8350f2f51969828e0/daml-lf/spec/daml-lf-1.rst)
   and Canton's [package validation errors](https://docs.digitalasset.com/operate/3.4/scaladoc/com/digitalasset/canton/ledger/error/PackageServiceErrors$$Validation$.html).

The second point is what makes the guarantees hold. A package built by a modified compiler is still
checked when it arrives. A guarantee that rests only on the author's compiler binds only honest
authors.

alt-canton has the same two points:

1. **`rustc` plus the `altcanton-contract` macros.**
2. **`ComponentRegistry` loading a component.**

Today the second point checks nothing about determinism. D1 adds that check.

## 3. Guarantee by guarantee

**Status** says how each claim about alt-canton was checked:

- **measured** means it was run, and section 4 says how.
- **read** means it was read from the code and not reproduced.

Daml facts come from Daml's documentation and the Daml-LF spec. They were not re-measured.

| Guarantee | Daml | alt-canton today | Status |
|---|---|---|---|
| A template declares its signatories | Compile error if missing | `Template::signatories` has no default, so it is a compile error. Empty at runtime is rejected, as in Daml | read |
| A choice declares its controllers and whether it consumes | Compile error if missing | `Choice::controllers` and `CONSUMING` have no default, so compile error. Empty at runtime is rejected | read |
| Party-set and precondition code cannot touch the ledger | `signatory` and `ensure` are pure expressions, not `Update` | Only `Choice::exercise` receives `&dyn Ledger`, so this is a compile error for honest code. A hand-written dispatch that calls the import traps in `Mode::Pure` (`tests/purity.rs`) | read |
| Payload values are serializable, typed data | Serializability is checked by the type checker | Sealed `PayloadField`. `f64`, `u64`, maps, nested records, tuple structs and generics are compile errors (`tests/ui/payload_*`) | read |
| No floats in contract data | No float type exists | Payload floats are a compile error. **Floats in computation compile and run.** None of the six fixtures contains a float or SIMD opcode | measured |
| No wall clock | Only `getTime`, which is ledger time | `std::time::SystemTime::now()` compiles and runs. All six fixtures import `wasi:clocks/system-clock` and `monotonic-clock` | measured |
| No randomness | None exists | `wasi:random` is linked with an OS seed. `HashMap` iteration order differed in 7 of 8 runs (safety report, finding 1) | measured there |
| No I/O | None exists | Filesystem, network and environment are denied by the default `WasiCtx`. Fixtures still import `wasi:cli/*`, and stdout and stderr reach the host | read |
| Integer overflow fails the transaction | `Int` overflow is a runtime error | Guests build with `--release` and no `overflow-checks`, so `i64` arithmetic wraps silently. `Counter`'s `t.count + 1` wraps at `i64::MAX` | read |
| A failing contract fails deterministically | `error` and `abort` fail the transaction | A panic becomes a wasm trap, which becomes a rejection. **This matches Daml and is not a gap** | read |
| Contract ids are typed | `ContractId Iou` at compile time, and checked again at runtime | `ContractId(String)` is untyped. `fetch::<T>` checks the template at runtime only | read |
| Unknown fields are rejected | The engine type-checks each value against its template | Extra leaves are accepted (safety report, finding 4) | measured there |
| Code identity is a hash | The package id is a hash of the archive | A module name (issue #37) | read |
| Authorization of nested actions | One level, checked at runtime | Being moved to Canton's rule in #214. **Out of scope here** | — |

The coordinator's earlier summary said that "every template must declare its signatories and
controllers" is something Daml has and we lack. **That is wrong.** We match Daml there. What we
lack is determinism, typed contract ids, schema enforcement, and checked arithmetic.

## 4. What was measured for this design

**The fixtures' imports and opcodes.** I installed `wasm-tools` 1.263.0 and ran it over the six
committed fixtures:

- `wasm-tools component wit` lists the same 15 imports in every fixture: `alt:contract/ledger`, 11
  `wasi:cli/*` interfaces, and `wasi:clocks/{monotonic-clock, system-clock, types}`.
- `wasm-tools print` finds 0 `f32.*`/`f64.*` opcodes and 0 SIMD opcodes in every fixture. A control
  grep for `i64.add` found 5 in `counter.wasm`, so the count is not empty because printing failed.

**A `no_std` guest probe.** This was built in a scratch directory outside the repository. It is a
`#![no_std]` crate with `extern crate alloc`, `wit-bindgen` 0.63 with
`default-features = false, features = ["macros", "realloc"]`, `dlmalloc` as the global allocator,
and a panic handler that executes `unreachable`. It implements the `contract` world from
`wit/contract.wit`.

- **Built for `wasm32-wasip3`, it fails to link.** The target's `crt1-reactor.o` needs
  `__wasm_task_hook` and `cabi_realloc` from wasi-libc. That target assumes `std`.
- **Built for `wasm32-unknown-unknown`, it compiles.** Wrapped with `wasm-tools component new`, it
  validates as a 33 KB component, against 117 to 125 KB for today's fixtures. **Its only import is
  `alt:contract/ledger@0.1.0`.**

**Not measured:** loading the probe into the real host. The host links more than the probe imports,
and that is allowed, so I expect it to load. Build step 1 starts by proving that.

## 5. Options

### D1. A load-time admission check (recommended: the guarantee)

`ComponentRegistry` inspects each component before it registers it, and refuses any that breaks one
of these rules:

1. **Imports.** The component imports `alt:contract/ledger` and nothing else. No WASI interface of
   any kind is allowed.
2. **No floats.** No core module contains an `f32.*` or `f64.*` opcode, or a float value type in a
   signature, local or global.
3. **No SIMD.** No `v128` type and no SIMD opcode. This also removes the relaxed-SIMD platform
   difference in the safety report's finding 7.
4. **No threads.** No shared memory and no atomics.

The check walks the component with `wasmparser`, which `wasmtime` already depends on, so it adds
no new dependency. A refused component fails at registration, with an error that names the rule and
the import or opcode. This is the analogue of Daml-LF validation on upload.

**Consequences:**

- Once rule 1 holds, the host stops linking WASI. `wasmtime_wasi`'s `add_to_linker` calls, the
  `WasiCtx` and the `ResourceTable` leave `host.rs`. There is then no clock to stub and no RNG to
  seed, so the safety report's finding 1 closes by removal rather than by configuration.
- Every guest must stop importing WASI. Under `std` on `wasm32-wasip3` that is impossible, which is
  why D1 needs D2.
- A banned float opcode is a coarse rule. A guest that never computes with floats can still pull
  float code in through `core::fmt` if it formats an `f64`. Today's fixtures contain none.
- **Tests that must fail without the check:** one hostile fixture that imports
  `wasi:clocks/system-clock`, one that executes `f64.add`, and one with a `v128` local. Each is
  refused at load. Deleting the matching rule turns exactly that test red. That gives three sabotage
  rows.

### D2. A `no_std` contract SDK (recommended: the compile errors)

Guests become `#![no_std]` with `extern crate alloc`, built for `wasm32-unknown-unknown`, and
wrapped into a component by `wit-component`. xtask can call that crate directly, so the build needs
no new CLI.

- **What becomes a compile error for an author:**
  - `std::time`, `std::thread`, `std::fs`, `std::env` and `std::net`.
  - `println!` and `eprintln!`.
  - `std::collections::HashMap`. `alloc::collections::BTreeMap` stays, and its order is
    deterministic.
  - Any dependency that needs `std`.

  `String`, `Vec`, `format!`, `Box` and `BTreeMap` all stay.
- **What stays legal:** `f64` arithmetic, which lives in `core`. D1's rule 2 catches it at load. An
  author can also run `clippy::float_arithmetic` to see it earlier, but a lint binds only the author
  who runs it.
- **`altcanton-contract` supplies the plumbing.** Gated on `cfg(target_arch = "wasm32")`, it provides
  the global allocator and the panic handler, so a guest crate writes neither. The `guest!` macro
  switches its three `::std::vec::Vec` paths to `alloc`. The crate already depends on nothing else.
- **Panic messages.** A `no_std` panic handler cannot print. It can format the message into a
  `String` and pass it to the existing `log` import before trapping, so a rejection still says why.
  Whether `log` should be allowed in `Mode::Pure` is unchanged: it already is.
- **The guests' unused `serde` and `serde_json` dependencies go.** Six of the eight guest
  `Cargo.toml`s list them, and no guest's source names either. Both are `std` by default.
- **Fixtures.** All six rebuild. The CLAUDE.md note that fixtures reproduce byte for byte across
  hosts needs re-measuring on the new target.

### D3. Keep `std` and stub WASI instead (not recommended)

The host links WASI with trapping clocks and a fixed-seed RNG, as the safety report's finding 1
offered.

- **For:** it is a few lines in `host.rs`, and guests keep `std`.
- **Against:** every rule is enforced only at runtime. An author learns that `SystemTime::now()` is
  banned when a transaction is rejected, not when the code compiles. A fixed seed also lets an author
  believe they have randomness. It is the right stopgap only if D2 is refused.

### D4. Integer overflow fails, as in Daml (recommended)

Guest builds turn on `overflow-checks`. The `build-contracts` invocation already passes
`--config profile.release.strip="symbols"`, so it adds `profile.release.overflow-checks=true` beside
it. An overflow then panics, which traps, which rejects.

- This is the author's build, so a hostile author can turn it off. That is acceptable, because
  overflow behaviour changes only that author's own contract's meaning. It is deterministic either
  way, so it is not a safety property. Wrapping and trapping are both the same on every participant.
- **Test:** `Increment` on a `Counter` at `i64::MAX` is rejected.

### D5. Typed contract ids (recommended, as a later PR)

`ContractId<T: Template>` replaces `ContractId(String)` as a payload field type and as the type of
`create`'s return and `fetch`'s argument. The wire stays a string, and `fetch` keeps its runtime
template check, as Daml does.

- A `fetch::<Token>` on a field typed `ContractId<Iou>` becomes a compile error.
- It touches every guest and the `guest!` macro. It is a separate PR because it changes author code
  everywhere, and D1, D2 and D4 do not depend on it.

### D6. Reject unknown payload fields (recommended; the safety report's finding 4)

The derived `from_leaves` rejects a leaf it does not know. Daml does this at runtime too, so it is
part of matching Daml rather than a compile-time rule. It is listed here because it is the value
half of "typed templates". It stays out of D1's PR because it changes what an existing client may
send.

### Out of scope here

| Item | Where it belongs |
|---|---|
| Nested authorization | #214 |
| Code identity as a hash | Issue #37 |
| One fuel budget per transaction, and a node cap | Safety report, finding 5 |
| Timestamp inside a list halts the node | Safety report, finding 2. This is a bug, not a language rule, and should be fixed regardless |
| Ledger time, Daml's `getTime` | Its own piece. See question G5 |

## 6. Residual differences after D1 to D4

Even after D1 to D4, these can still differ between participants. Daml's engine runs one semantics
on every platform. Here, wasmtime and Cranelift sit underneath.

- **Stack exhaustion.** How deep a guest can recurse before it traps depends on the native stack each
  architecture's code uses. A transaction that recurses close to the limit could pass on arm64 and
  trap on x86-64.
- **Fuel.** How much fuel an operation costs is wasmtime's choice and can change between versions.
  A transaction close to `FUEL_PER_CALL` could pass on one wasmtime version and fail on another.

Both bite only near a limit, and today's contracts are nowhere near one. The candidate dispositions
are an accept that names them, or pinning the wasmtime version in a domain's topology parameters.
That is question G6.

## 7. Recommendation

Build **D1, D2 and D4 as one PR.** D1 without D2 refuses every existing guest. D2 without D1 binds
only honest authors. D4 is one build flag. Then build **D6**, and then **D5**.

**D3 is not needed** once D1 and D2 land. The host no longer links WASI, so there is nothing to stub.

**What that buys:** a package that reaches the clock, randomness, I/O, floats, SIMD or threads is
refused by every participant at load, whoever compiled it. That matches what Daml-LF validation
gives. An honest author sees the clock, randomness, I/O and `HashMap` as compile errors. Floats show
up at load rather than at compile time, which is the one place this stays behind Daml.

## 8. Questions for György

- **G1.** Contracts become `no_std` plus `alloc` (D2). Authors lose `std`, `HashMap` and any
  dependency that needs `std`, and keep `String`, `Vec`, `BTreeMap` and `format!`. Is that
  acceptable? *Recommended: yes.*
- **G2.** Floats: refuse any float opcode at load (D1 rule 2), or allow them and canonicalize NaNs?
  *Recommended: refuse.* It matches Daml, and no fixture uses them.
- **G3.** Integer overflow traps, as in Daml (D4)? *Recommended: yes.*
- **G4.** Typed contract ids (D5): in this piece, or later? *Recommended: later, as its own PR.*
- **G5.** Once the clock is gone, contracts have no time at all. Should a later piece add ledger time
  the way Daml's `getTime` does? *Recommended: yes, as its own design.*
- **G6.** Stack depth and fuel accounting can differ by architecture and by wasmtime version. Accept
  that with a name, or pin wasmtime per domain? *Recommended: accept now, revisit with issue #37.*

## 9. Build sketch, once approved

1. **Probe.** Load the `no_std` probe component into the real host, under today's linker.
2. **`altcanton-contract`.** Make it `no_std`-ready: the allocator and panic handler behind
   `cfg(target_arch = "wasm32")`, and `alloc` paths in `guest!`.
3. **Guests.** Port the six guests and `adversarial-guests/probes` to `no_std`, and drop
   `serde`/`serde_json`.
4. **xtask.** `build-contracts` builds for `wasm32-unknown-unknown`, wraps the result with
   `wit-component`, strips it, and turns on `overflow-checks`.
5. **Admission.** Add the admission check to `ComponentRegistry`. Remove WASI from the linker.
6. **Hostile fixtures.** Add three, one per rule (WASI import, float opcode, `v128`), with sabotage
   rows.
7. **Overflow test.** Add D4's test.
8. **Docs.** Correct `docs/contract-language.md:787-788`, which says WASI is deny-all today, and add
   a CHANGELOG entry.
