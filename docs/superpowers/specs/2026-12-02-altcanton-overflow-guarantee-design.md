# Overflow traps whatever the build: checked ledger numbers and verified builds

**Approved by György on 2026-12-02 with every recommendation (O-Q1 to O-Q5).**

2026-12-02. **Context.** #221 made contracts `no_std` and added a load-time admission check:
`altcanton_execution::admission` refuses any component that imports more than
`alt:contract/ledger`, or that uses floats, SIMD, threads, GC or the async builtins. It also turned on
`overflow-checks` in the guest build. That build flag was the design's whole answer to integer
overflow (its design, #215, was closed unmerged; its reasoning stays on that PR). It accepted that an
author could build without the flag. On 2026-12-02 György rejected that limit ("the design accepted
this, but it's wrong"). On the decision card he chose **checked types plus
verified builds**. This document says what each half means. It has open questions (§6), and nothing
gets built until he answers them.

## 1. The problem

`just build-contracts` turns on `overflow-checks` in `just build-contracts`. #221 builds it, and
`tests/overflow.rs` pins it: `Increment` on a `Counter` at `i64::MAX` traps.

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
  `From<i32>` and `TryFrom<Int> for usize`. No `Wrapping`-style or `wrapping_*` methods exist on `Int`.
- **Division by zero and `MIN / -1` already panic in Rust under any profile.** `Int` keeps that
  behaviour, so every arithmetic failure has one meaning: the transaction is rejected.
- **What this does not cover.** An author can still convert to `i64`, compute on it, and convert back.
  Helper code written on raw `i64` follows the build's flags. O2 covers it.

**Change to #218.** In V6's table, the row `()`, `bool`, `i64`, `String` becomes `()`, `bool`, `Int`,
`String`. `Numeric<S>` is checked as above. N1 to N7 are otherwise unchanged. If #218 merges first,
this lands as N8. If it lands first, #218 builds on it.

**Cost.** This touches every guest that holds an integer field: `counter`, `iou`, `market`, `token-lib`
and `disclosure-lib` today, plus the probes. The guests' integers move to `Int`, and the six fixtures rebuild once.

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
  channel, `wasm32-unknown-unknown`, the toolchain's `wasm-component-ld`, `overflow-checks`, strip,
  the `CARGO_HOME` remap, and `RUSTFLAGS` hidden. A recipe gets a short version string, so a later
  toolchain bump names a new recipe and old packages keep the recipe they were built with.
- **The check.** `altcanton-topology vet <bundle>` rebuilds the bundle in a scratch directory under
  the bundle's recipe and compares the SHA-256 with the package id. It signs the `VettedPackage`
  only on a match. On a mismatch it refuses, and prints both hashes and the recipe.
- **The bundle's hash goes on the ledger.** `VettedPackage` gains `source: [u8; 32]`, the SHA-256 of
  the bundle. Anyone can see which source a participant checked, and a second participant can
  check the same bundle.

**Why the operator's tool and not the node.** Rebuilding needs a Rust toolchain and tens of seconds
to minutes of CPU. Putting that in the participant process would make every node carry a compiler.
Vetting is already the operator's decision, signed with the operator's key, and the parties who are
protected are the ones that operator hosts. The node keeps checking the hash (C3) and the vetting
(C5) as the code-identity design says. See O5 for the alternative.

**What this rests on.** The build must reproduce across hosts. It does for the six fixtures on Linux
at any path and under any `CARGO_HOME` (measured 2026-12-01 for #221). A Mac rebuild of the
`no_std` fixtures has not been run yet. The std fixtures did reproduce on a Mac. O2's first PR
runs it, and adds a CI job that rebuilds every fixture and compares hashes, so a regression in
reproducibility fails a check rather than a vetting.

**What it closes besides overflow.** A component built with patched dependencies, a different
`altcanton-contract`, extra rustc flags, or a hand-edited wasm section now fails vetting, because
its bytes do not rebuild from the bundle.

## 5. Together

| Attack | O1 alone | O2 alone | Both |
|---|---|---|---|
| Ledger integer arithmetic wraps | closed | closed | closed |
| Helper arithmetic on raw `i64`, built without checks | open | closed | closed |
| Any other build flag, patched dependency or edited bytes | open | closed | closed |
| An honest participant that vets without rebuilding | closed for ledger numbers | open | closed for ledger numbers |

The last row is why O1 still matters with O2. O2 is a procedure an operator can skip, by signing a
`VettedPackage` with another tool. O1 is in the code a reviewer reads, so it holds for whoever skips
the procedure.

## 6. Questions for György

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

1. **O1** as one PR, after #221. It adds `Int`, the derive refusal, the guests' move to `Int`, and a
   test that `Int` traps in a guest built *without* `overflow-checks`. That test is the one that
   proves the point, and #221's `overflow.rs` keeps its own.
2. **O2** after the code-identity PRs, because it extends their `VettedPackage`. Its first PR adds
   the Mac rebuild and the CI reproducibility job, and its second adds the bundle, the recipe and
   `vet`.
