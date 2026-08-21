# The error channel on the guest exports — design

Sub-project 4 of the guest-dispatch work. It implements §14 item 1 of
`2026-08-20-altcanton-guest-dispatch-codegen-design.md`, and it goes past that
item on three points the pilot decided on 2026-08-21.

A throwaway spike measured every load-bearing claim below, at base commit
`d5f6e65`. §13 lists the evidence. Read a claim there as a measurement, not as an
argument.

## 1. What this changes

Five WIT exports gain an error channel.

| Export | Today | After |
|---|---|---|
| `signatories` | `list<string>` | `result<list<string>, string>` |
| `observers` | `list<string>` | `result<list<string>, string>` |
| `controllers` | `list<string>` | `result<list<string>, string>` |
| `choice-observers` | `list<string>` | `result<list<string>, string>` |
| `consuming` | `bool` | `result<bool, string>` |

Two more exports already carry a channel. `exercise-choice` and `precond` keep
their signatures, and §4 changes how the host words their rejections.

## 2. The defect this fixes

`run_exercise` calls `consuming` first (`interp.rs:135`). `consuming` returns a
bare `bool`, so an unknown choice yields `false`. `controllers` then returns an
empty list, and `required_parties` rejects. The rejection is correct and it names
the wrong cause.

The spike measured it against a pristine copy of `d5f6e65`:

```
Reject("Controllers on counter#Counter returned no parties")
```

`run_exercise_command` takes the choice as a `&str`, so a submitter typo reaches
this path directly. The misleading message is therefore user-facing and ordinary.

The same rejection covers a second, unrelated fault. A known choice whose argument
does not decode also reaches the host as an empty party set, and it produces the
identical text. §6 closes that.

## 3. The host reports a guest error as a rejection

`party_list_export` and `consuming_of` map `Err(msg)` to `ExErr::Reject`.

A guest that cannot answer names a deterministic contract logic error. The error
reproduces on every replay, and the author owns the fix. That is the same
reasoning `required_parties` already records for an empty party set, so the two
faults reject alike. Neither traps the guest.

No new `RejectionReason` variant appears, and no new `ExErr` variant appears.

## 4. One convention for all seven exports

**The host names the code ref. The guest names only what the host cannot.**

The pilot chose this on 2026-08-21, then extended it to all seven exports.

| Export | Host wrapper |
|---|---|
| `signatories`, `observers`, `controllers`, `choice-observers` | `{which:?} on {code_ref} failed: {msg}` |
| `consuming` | `Consuming on {code_ref} failed: {msg}` |
| `precond` | `Precondition on {code_ref} failed: {msg}` |
| `exercise-choice` | `Exercise on {code_ref} failed: {msg}` |

The generated table therefore emits two messages, and neither carries a code ref.

- A per-template export answers `unknown template`.
- A per-choice export answers `no choice {c}`.

The last two rows change existing text. `precond` used to answer `precondition
failed: {msg}`, which named the wrong cause whenever the template was unknown. No
precondition ran in that case. `exercise-choice` used to pass the guest message
through unchanged, so the guest had to name the code ref itself.

Extending the convention removes both exceptions. It also removes a wording drift
the five new exports would otherwise introduce: `signatories` answering `unknown
template` beside `precond` answering `unknown template counter#Nope`.

### 4.1 What the composed messages become

The spike measured all four, through the real compiled `counter` component.

```
Reject("Consuming on counter#Counter failed: no choice Ghost")
Reject("Controllers on counter#Counter failed: missing field `other` at line 1 column 17")
Reject("Precondition on counter#Nope failed: unknown template")
Reject("Precondition on counter#Counter failed: count must be >= 0")
```

Each one names the export that was called, the code ref it was called on, and the
cause.

### 4.2 A per-choice export cannot separate two faults

An unknown template and an unknown choice fall through the same arm, because the
dispatch key is a triple. The guest answers `no choice Bump` for both. Only the
host's code ref prefix tells a reader which fault happened.

This is not a regression, and the composed message stays correct. The spec records
it because the guest message alone is ambiguous, and a future reader will meet it.

## 5. The generated table

Each of the five exports wraps its arm in `Ok(..)` and answers `Err(..)` on the
fall-through. `consuming` keeps `Ok($crate::choice_consuming::<$ch>())`, because
`choice_consuming` returns a bare `bool`. The four list exports return their
helper's `Result` directly, per §6.

No guard changes. The four `guest!` guards keep their mechanisms and their
messages, and `Listed` keeps its role.

No guest author writes anything new. `counter`, `iou` and `disclosure` need no
source change at all, and only their generated `bindings.rs` moves. That is
sub-project 1's payoff arriving as §14 predicted.

## 6. The four list helpers propagate a decode failure

`tpl_signatories` and `tpl_observers` answered `unwrap_or_default()` on a decode
failure. `choice_controllers` and `choice_observers_of` answered `Vec::new()`.
All four now return `Result<Vec<Party>, String>` and propagate the error.

```rust
pub fn tpl_signatories<T: Template>(ca: &[u8]) -> Result<Vec<Party>, String> { Ok(decode::<T>(ca)?.signatories()) }
pub fn choice_controllers<C: Choice>(ca: &[u8], a: &[u8]) -> Result<Vec<Party>, String> {
    Ok(decode::<C>(a)?.controllers(&decode::<C::Tpl>(ca)?))
}
```

This is a public interface change in `altcanton-contract`. The pilot took it on
2026-08-21, under the rule that a conceded gap gets closed rather than accepted.

The create path was already safe. `precond` runs before `signatories`, and
`tpl_precond` already propagated its decode error with `?`. The exercise path was
not. `run_choice` propagates the same error, and it never runs, because
`controllers` rejects first. So the right message existed downstream and no
submitter ever saw it.

## 7. The adversarial rig keeps every probe

`probes` keeps its hand-written table, per §8 of the codegen spec. Its
fall-throughs answer `Ok(vec![])` and `Ok(false)`, not `Err`.

That choice is load-bearing. `Mute` must keep reaching the host as an empty party
set, because that is the fault the rig measures. An `Err` there would measure the
new channel instead, and `error_kinds.rs` would then pass for the wrong reason.

`Naughty` keeps answering `Ok(vec!["alice"])` from `signatories`, so `purity.rs`
still reaches the trap through a pure export.

Both suites pass unchanged, which is the evidence that the rig still measures what
it was built to measure.

### 7.1 The channel needs no new probe

A guest can now lie in a new way. It can answer `Err` where parties are owed.

No new probe is needed, because the host cannot tell that guest apart from an
honest one reporting an unknown key. Both reach `party_list_export` as
`Err(msg)`, and both reject through the same line. The generated table's
fall-through already exercises that line on a real compiled component, so the
path carries cover.

## 8. Guest crates become their own workspace roots

Each guest manifest gains an empty `[workspace]` table.

The four guest crates sit outside the workspace through the root manifest's
`exclude = ["example-contracts", "adversarial-guests"]`. Those paths resolve
against the real checkout. A guest inside `.claude/worktrees/<name>/` walks up,
finds the root manifest, and is neither a member nor excluded. `cargo component
build` then fails:

```
error: current package believes it's in a workspace when it's not
```

An empty `[workspace]` table stops the upward walk. Until this lands, any branch
that touches a guest is unbuildable in a worktree, and this sub-project touches
all four.

The pilot chose to carry this in the same pull request, because the work cannot
build without it.

## 9. Testing

### 9.1 In `altcanton-contract`

The `#[cfg(test)] pub mod bindings` stand-in mirrors the five new signatures. Its
existing tests move from a bare value to a `Result`.

`the_five_channelless_exports_stay_silent_for_now` is the test sub-project 1 wrote
to pin today's behaviour. It becomes `the_five_exports_report_a_key_they_do_not
_know`, and its assertions become the exact bare messages. That rename is the
change made visible in a diff, which is what the pin was for.

One test is new. `an_undecodable_choice_argument_is_reported_not_swallowed` calls
`controllers` on a listed choice with an argument that does not decode, and it
asserts the decode fault reaches the caller.

A guest message is now a fragment, so these tests assert the bare half only.

### 9.2 In `altcanton-execution`

The composed text is observable through the host alone, so the host owns its
assertions. The plan must add one test per composed message in §4.1. Without them
the wrapper's wording ships uncovered, and §4's whole point is the wording.

`toolchain.rs` calls the exports directly through its own `bindgen!`. Its
`consuming` assertions move to the `Result` form, and the unknown-choice case
becomes the one place that reads the error channel on a real compiled component
rather than on the in-crate stand-in.

`error_kinds.rs` and `purity.rs` stay unchanged, per §7.

### 9.3 What conformance cannot do here

`conformance` re-runs a guest fixture and compares the result against itself. Both
sides change together, so it cannot detect a changed guest. It proves the
transaction still replays byte for byte, and it proves nothing about the messages.
Only the tests in §9.2 cover those.

## 10. Dependencies

None. No crate is added, and no version moves.

## 11. Docs

- `docs/contract-language.md`: record that five exports now carry an error
  channel. Record the §4 convention, so an author writing a hand-written table
  words its messages the same way.
- `adversarial-guests/README.md`: record §7, and say why the fall-throughs stay
  `Ok(vec![])`.
- `CHANGELOG.md`: the ABI change, the helper signatures, the message convention,
  and the guest workspace fix.
- `CLAUDE.md`: no change.

## 12. Alternatives considered

### 12.1 Trap instead of reject

Rejected. A guest that cannot answer produces a deterministic, reproducible error
that the author owns. A trap is for a guest that breaks the host's guarantees, and
`purity.rs` owns that case.

### 12.2 The guest names the code ref

Rejected on 2026-08-21. The host knows the code ref on every call, so a guest that
repeats it doubles the text. The spike measured the doubling:
`Consuming on counter#Counter failed: no choice Ghost on counter#Counter`.

It also costs Wasm in every fall-through, because each `format!` then interpolates
two more fields.

### 12.3 Leave `precond` and `exercise-choice` alone

Rejected on 2026-08-21. It keeps this sub-project smaller and it leaves the
generated table carrying two wordings for one condition. It also leaves
`precondition failed` naming the wrong cause for an unknown template.

### 12.4 Defer the decode gap

Rejected on 2026-08-21, under the rule that a conceded gap gets closed. Deferring
ships a known misleading rejection on a path a submitter reaches with a typo in a
choice argument.

## 13. Verified by spike

The spike ran in the worktree `.claude/worktrees/spike+error-channel`, from base
commit `d5f6e65`. It changed the ABI, the host, the helpers, the macro, the rig
and the four manifests, then rebuilt all four fixtures.

| Claim | Evidence |
|---|---|
| The ABI compiles on the host side | `cargo check -p altcanton-execution` passes; `bindgen!` re-reads the WIT |
| The ABI compiles on the guest side | `just build-contracts` regenerates four `bindings.rs` and builds four components |
| The regenerated guest carries the new signature | `fn consuming(code: CodeRef, choice: String) -> Result<bool, String>` |
| The macro expansion needs no repair | every compile error landed in a test, none in the expansion |
| Three guests need no source change | only their generated `bindings.rs` moved |
| §2's defect is fixed | before and after messages measured against a pristine `d5f6e65` copy |
| The decode gap is closed | `Controllers on counter#Counter failed: missing field 'other' …` |
| All seven exports read alike | the four messages in §4.1 |
| The rig still measures its own faults | `error_kinds` and `purity` pass unchanged |
| The suite does not move | see §13.1 |

### 13.1 The numbers, and the commit they were measured at

Measured at the spike tip, from base `d5f6e65`.

- The non-Docker group gives **188 passed, 0 failed, 2 ignored**. The same group at
  `d5f6e65` gives 187, 0 and 2. The extra test is §9.1's new one.
- `altcanton-contract` alone gives **19 passed**, against 18 at `d5f6e65`.
- `just test-contracts` gives **4 passed**.
- `cargo clippy --all-targets` gives the same **7** pre-existing warnings.
- The Docker-backed groups were not re-run. This change touches no store, no view
  and no ledger code, and the plan re-runs them before the pull request.

### 13.2 The Wasm cost, and a claim this spec does not make

| Guest | Templates / choices | Size change |
|---|---|---|
| `counter` | 1 / 3 | +1.2 KB |
| `disclosure` | 3 / 2 | +0.7 KB |
| `iou` | 1 / 1 | +5.8 KB |
| `probes` | hand-written | −1.6 KB |

The growth does not track the number of dispatch arms. `iou` has the fewest arms
and grows most. This spec offers no explanation, because it measured none. Do not
read a fixture's size as a proxy for the work this change does.

## 14. Non-goals

- No change to the `Template`, `Choice` or `Ledger` traits.
- No change to the model, the store, the proto or the Layer 3 wire format.
- No change to the payload encoding.
- No new `RejectionReason` variant and no new `ExErr` variant.
- No new escape hatch on `guest!`.
- No change to the four `guest!` guards.
- No reformatting. `cargo fmt --check` is not a gate in this repo.

## 15. Open points for the plan

1. **Where the host-side message tests live.** `error_kinds.rs` already owns the
   rejection-wording tests, and it may take four more. The plan decides whether a
   new file reads better.
2. **Whether `run_choice_body` should prefix an author's own error.** An author
   returning `Err("insufficient balance")` from `exercise` now reads as
   `Exercise on iou#Iou failed: insufficient balance`. That is consistent, and it
   is longer than what an author wrote. The plan confirms the reading.
3. **The order of the two concerns in the branch.** The guest manifest fix is
   independent and it unblocks the rest. The plan decides whether it lands as the
   first commit.
4. **Whether `docs/contract-language.md` needs a worked example** of a
   hand-written table under the new convention, or whether naming the rule is
   enough.
