# Overflow traps whatever the build: checked ledger numbers and verified builds

**Approved by György on 2026-12-02 with every recommendation (O-Q1 to O-Q5).** O1 and O-Q4's CI job
are built: #226 (a panic's message reaches the host), #227 (`Int`) and #228 (the reproducibility job).
O2's bundle and `vet` wait for code identity part 3 (#232). §8 lists what the O2 build must settle.

2026-12-02. **Context.** #221 made contracts `no_std` and added a load-time admission check:
`altcanton_execution::admission` refuses any component that imports more than
`alt:contract/ledger`, or that uses floats, SIMD, threads, GC or the async builtins. It also turned on
`overflow-checks` in the guest build. That build flag was the design's whole answer to integer
overflow (its design, #215, was closed unmerged; its reasoning stays on that PR). It accepted that an
author could build without the flag. On 2026-12-02 György rejected that limit ("the design accepted
this, but it's wrong"). On the decision card he chose **checked types plus
verified builds**. This document says what each half means. §6 records his answers.

## 1. The problem

`just build-contracts` builds every guest with `overflow-checks` on, and #221's `tests/overflow.rs`
pinned it: `Increment` on a `Counter` at `i64::MAX` traps.

That flag binds only whoever runs the build. A component's bytes do not say whether the checks were
on. Rustc expands `a + b` either to an `i64.add` alone or to an `i64.add` followed by a branch to a
panic. Both shapes are legal wasm, and an author can also write the second one by hand. So
admission cannot tell the two builds apart. A hostile author who builds without the flag ships
a contract whose `t.count + 1` wraps silently.

The earlier design called that acceptable, because wrapping is deterministic, so participants still agree. That is
true of ledger *safety*. It is false of the guarantee a party relies on when it vets a package. The
party reads `count + 1` in the source, or has it read, and expects what Daml gives: arithmetic that
fails on overflow. The deployed bytes do something else, and nothing in the system can notice.

The wider form of the problem is that **nothing ties a vetted component to the source a reviewer
read.** Overflow is the case we found, but every build flag and every patched dependency has the
same gap.

## 2. What Daml does

Daml has no such flag. `Int` arithmetic throws `ArithmeticError` on overflow by the language's
definition. The Daml-LF engine applies that rule, not the author's compiler, so a participant that
vets a DAR gets Daml's semantics whoever built it. `Numeric n` is the same: a result that does not
fit 38 digits at scale `n` throws. Daml's guarantee therefore comes from the *semantics of the vetted
artefact*, not from trust in its build.

We run native wasm, not an interpreted IR, so we cannot give the artefact that semantics after the
fact. We can close the gap from two sides, and the decision card chose both.

## 3. O1. Checked ledger numbers (the type half)

`altcanton-contract` gains `Int`, a newtype over `i64` whose `+`, `-`, `*`, `/`, `%`, negation and
the `*Assign` forms call `checked_*` and trap on `None`. It traps whatever the build profile says,
because the check is in our code, not in rustc's flag. `Numeric<S>` from #218 (V6) is defined the same
way from the start: a result whose mantissa leaves Daml's 38 digits traps.

- **`Int` is the payload integer type.** `#[derive(Payload)]` maps `Int` to Value `Int64`. It
  **refuses an `i64` field** with a compile error that names `Int`. Without the refusal, a field typed
  `i64` keeps silent wrapping one keystroke away, and `Counter` would keep its `t.count + 1` on a raw
  `i64`.
- **Conversions are explicit and cheap.** They are `Int::new(i64)`, `Int::get(self) -> i64`,
  `From<i64>`, `From<i32>`, `From<Int> for i64` and `TryFrom<Int> for usize`. No `Wrapping`-style or
  `wrapping_*` methods exist on `Int`.
- **What #227 built besides the operators.** It added `checked_*` forms for a contract that handles
  overflow itself, `abs`, `pow`, `Sum` and `Product` (by value and by reference), and `i64 op Int`, so
  `1 + count` stays checked. Each one exists so that an author never needs `.get()` to compute.
- **How the refusal works.** The derive never names `i64`. `i64` no longer implements the payload
  traits, so a field of that type fails their bounds, by any spelling or alias. The traits'
  `on_unimplemented` note names `Int`, and the `payload_i64` compile-fail case pins it.
- **Division by zero and `MIN / -1` already panic in Rust under any profile.** `Int` keeps that
  behaviour, so every arithmetic failure has one meaning: the transaction is rejected.
- **What this does not cover.** Any arithmetic on a primitive integer follows the build's flags. That
  includes `Int::get` then `i64` arithmetic, the `i64` operand of a mixed form such as
  `count + a * b`, a `usize` in `len() - 1`, and `Timestamp(pub i64)`'s field, as in `t.0 + delay`.
  #218's `Date` will be the same. O2 covers every one of them, because O2 binds the build flags
  themselves. Checked time arithmetic belongs to the ledger-time design (#222), which decides
  `Timestamp`'s API.

**Change to #218.** #218 merged first, so this PR amends its V6 table: the row `()`, `bool`, `i64`,
`String` becomes `()`, `bool`, `Int`, `String`, and a note under the table says `Numeric<S>` traps
on overflow as above. N1 to N7 are otherwise unchanged.

**Cost.** This touches every guest that holds an integer field: `counter`, `iou`, `market`, `token-lib`
and `disclosure-lib` today, plus the probes. The guests' integers move to `Int`, and the fixtures rebuild once.

## 4. O2. Verified builds at vetting (the build half)

The code-identity design (C1) makes a package id the SHA-256 of the component's bytes, and C5 makes
vetting a co-signed `VettedPackage { participant, module, package }` topology transaction. O2 adds
one rule to vetting: **a participant vets a package only after rebuilding it from source with the
pinned recipe and getting the same hash.**

- **A source bundle.** A package is published as its component plus a source bundle: the guest
  crate, `altcanton-contract` and `altcanton-contract-macros` at the versions it built against, its
  `Cargo.lock`, and every dependency vendored (`cargo vendor`). A rebuild then needs no network.
  Today's guests are path dependencies of the workspace, so the bundle tool writes them as one small
  workspace.
- **The pinned recipe.** It is what `just build-contracts` does today: the `rust-toolchain.toml`
  channel (1.100.0), `wasm32-unknown-unknown`, the toolchain's `wasm-component-ld`, `overflow-checks`,
  strip, two path remaps, and `RUSTFLAGS` hidden. The remaps are `CARGO_HOME` to `/cargo`, and the
  `rust-src` sysroot to `/rustc/<commit>`. #228 added the second after its CI job found the sysroot
  path in every fixture. A recipe gets a short version string, so a later
  toolchain bump names a new recipe and old packages keep the recipe they were built with.
- **The check.** #232 gives the topology tool a `vet <participant> <module> <hex|file.wasm> [--sign]`
  command. The synchronizer signs a vetting with its topology key, and the tool adds the participant's
  co-signature. O2 adds a bundle form, `vet <participant> <bundle>`. It rebuilds the bundle in a
  scratch directory under the bundle's recipe, checks the rebuilt component's `module()` against the
  module it vets, and compares the SHA-256 with the package id. It co-signs only on a match. On a
  mismatch it refuses, and prints both hashes and the recipe. The hex and `.wasm` forms stay, as the
  bypass §5 accepts.
- **The bundle's hash goes on the ledger.** `VettedPackage` gains `source: [u8; 32]`, the SHA-256 of
  the bundle. Anyone can see which source a participant checked, and a second participant can
  check the same bundle.

**Why the operator's tool and not the node.** Rebuilding needs a Rust toolchain and tens of seconds
to minutes of CPU. Putting that in the participant process would make every node carry a compiler.
Vetting is already the operator's decision, signed with the operator's key, and the parties who are
protected are the ones that operator hosts. The node keeps checking the hash (C3) and the vetting
(C5) as the code-identity design says. See O5 for the alternative.

**What this rests on.** The build must reproduce across hosts. #228's CI job rebuilds the seven
fixtures on every pull request, on GitHub's Ubuntu runner, and fails on any byte difference. Its
first run after #226 caught the `rust-src` sysroot path, which is how the second remap came about.
A Mac rebuild of the `no_std` fixtures is still owed: the std fixtures reproduced on a Mac, but the
remaps and the linker path depend on the host triple, and the CI job cannot see a Mac divergence.

**What it closes besides overflow.** A component built with patched dependencies, a different
`altcanton-contract`, extra rustc flags, or a hand-edited wasm section now fails vetting, because
its bytes do not rebuild from the bundle.

## 5. Together

| Attack | O1 alone | O2 alone | Both |
|---|---|---|---|
| Ledger integer arithmetic wraps | closed | closed | closed |
| Arithmetic on any primitive integer (`Int::get`, `usize`, `Timestamp.0`), built without checks | open | closed | closed |
| Any other build flag, patched dependency or edited bytes | open | closed | closed |
| An honest participant that vets without rebuilding | closed for ledger numbers | open | closed for ledger numbers |

The last row is why O1 still matters with O2. O2 is a procedure an operator can skip, by signing a
`VettedPackage` with the hex or `.wasm` form, or with another tool. O1 is in the code a reviewer reads, so it holds for whoever skips
the procedure.

## 6. Questions for György, answered

György answered all five on 2026-12-02: every recommendation, as written below.

- **O-Q1.** `Int` replaces `i64` as the payload integer type, and the derive refuses `i64` fields
  (§3)? *Recommended: yes.* Allowing both keeps the trap one keystroke from silent wrapping.
- **O-Q2.** `Numeric<S>` in #218 traps on overflow the same way, and #218's V6 table changes as in §3?
  *Recommended: yes.*
- **O-Q3.** Vetting rebuilds the source bundle in the operator's tool, and `VettedPackage` records the
  bundle's hash (§4)? *Recommended: yes.*
- **O-Q4.** A CI job rebuilds every fixture and compares hashes, after one Mac rebuild of the `no_std`
  fixtures? *Recommended: yes.* O2 is only as good as reproducibility.
- **O-Q5.** Should the participant node refuse a package with no `source` on its `VettedPackage`? This
  would not prove a rebuild, only that a bundle was named. *Recommended: yes, as a cheap
  backstop.* The rebuild itself stays in the tool.

## 7. Order

1. **O1. Built.** #227 added `Int`, the derive refusal and the guests' move to `Int`. It also added
   `counter_unchecked.wasm`, `counter` built without `overflow-checks`.
   `an_overflowing_increment_traps_without_overflow_checks` asserts its trap by the message
   "Int overflow: add of 9223372036854775807 and 1". That message reaches the host since #226.
2. **O-Q4's CI job. Built** as #228. The Mac rebuild is still owed.
3. **O2's bundle, recipe and `vet`**, after code identity part 3 (#232), because they extend its
   `VettedPackage`.

## 8. What the O2 build must settle

An independent review of this design (2026-12-03) found these. They are build questions, not
changes to what György approved.

- **A vendored rebuild must reproduce the published bytes.** Cargo hands rustc absolute paths for
  crates outside the workspace, so under `cargo vendor` dlmalloc's panic locations would name the
  scratch directory, not `/cargo/registry/...`. The bundle also needs `crates/altcanton-execution/wit`,
  which every guest's `generate!` reads, and the root workspace's `[workspace.package]` and
  `[workspace.dependencies]`. Its `Cargo.lock` must build under `--locked`, not re-resolve. The answer
  is to define a package id as the output of building its bundle, on both sides: a fixed in-bundle
  layout, a remap of the bundle root, and the published fixtures built from bundles.
- **O-Q5's refusal is a fold rule.** A `VettedPackage` without `source` must be refused by the
  topology fold, which every member computes alike, not by one node's local check. Otherwise
  participants disagree about what is vetted. #232's `with_vetting`, `vet_fixtures` and both demos
  then need a `source`.
- **How `source` joins #232's mapping.** The mapping is keyed by (participant, package), so a vetting
  with a new `source` replaces the old one. A `remove` must say whether it carries `source`. The
  signing tag must cover `source`, with a sabotage row that drops it. On the wire, `source` is a
  required 32-byte field, so an absent one fails decoding rather than reading as empty.
- **macOS.** The remaps and the linker path depend on the host triple. The Mac rebuild above
  settles whether a bundle built on Linux vets on a Mac.
