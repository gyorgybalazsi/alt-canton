# Handover — alt-canton, 2026-08-22 (§14 item 5's helper moved to `altcanton-contract`)

This branch is `refactor/create-args-in-contract`, branched from `69d132c`, the merge of PR #35. It
moves one helper between two crates and changes nothing a ledger does. Read it as a layering
correction, not as a sub-project.

**PR #35 shipped §14 item 5 in the wrong crate, and this puts it back.** That PR added
`Command::create` and `Command::exercise` to `altcanton-execution`, and made the host depend on
`altcanton-contract` to do it. The dispatch-codegen spec's §14 item 5 names `create_args`, places it
in `altcanton-contract`, and says of items 4 and 5 together: **"Neither needs a host change."** The
shipped version was a host change. The pilot read the argument and asked for the follow-up.

## What this branch does

1. **`altcanton_contract::create_args` takes the template and a code-ref constructor**, and returns
   `(code_ref(T::MODULE, T::NAME), serde_json::to_value(tpl)?)`. A client calls it as
   `create_args(&token, CodeRef::new)` and assembles the `Command::Create` from the two.
2. **`altcanton_contract::exercise_args` returns `(C::NAME, serde_json::to_value(arg)?)`.** §14 names
   only `create_args`. This is its counterpart, because a choice name written as a string carries the
   hazard a code ref written as a string did.
3. **`impl Command { … }` is deleted from `crates/altcanton-execution/src/interp.rs`**, and
   `altcanton-contract` moves from that crate's `[dependencies]` to its `[dev-dependencies]`.
4. Four documents now describe the shipped shape.

**The helpers cannot return a `Command`.** A `Command` carries an `altcanton_model::CodeRef`, and
`altcanton-contract` does not depend on `altcanton-model`. Adding that edge would make every guest
compile the model crate, `sha2` included, into wasm. So option A from PR #35's own table is what §14
asked for, and PR #35 rejected it for the wrong reason: it said A leaves the command "not really
typed", when what §14 bought is a name nobody types twice.

**`create_args` takes the constructor rather than returning a pair of strings, and that is the
whole safety argument.** The crate cannot build a `CodeRef`, but it can call one. So the module and
the name reach `CodeRef::new` in the order `create_args` chose, and on the ordinary call the client
writes no order at all.

**The dev-dependencies are the point, not an oversight.** No host source names `Template` or
`Choice`, and no consumer of `altcanton-execution` sees either crate, so a dev-dependency is not a
host change. The two dev edges exist so `tests/cross_package.rs` can build a command from the very
type the `token` component compiles. Drop them and that end-to-end proof has to move into
`token-lib`'s own tests, where it can no longer reach a `Command`.

## What this branch costs

**The transposition hazard is closed. A narrower one is not, and saying so precisely matters.**

The branch shipped for nine review rounds returning `(&'static str, &'static str, Value)`, with four
documents saying a caller could swap the two strings and that no helper could stop it. Issue #42
carried that. **The second half was false**, and an independent review found the counter-example:
take the constructor as an argument. Issue #42 is closed and the documents are corrected. **Do not
restore the three-value tuple.**

**Returning a pair costs a hazard the constructors did not have, on both helpers, and issue #44
carries it.** A client with two templates in scope can pair one template's code ref with the other's
arguments; one with two choices in scope can pair one choice's name with the other's argument.
Measured: `Precondition on token#Token failed: missing field 'issuer'` and
`Controllers on token#Token failed: missing field 'to'`. Both blame the defining package for the
submitter's mistake, and two structurally compatible payloads make it silent instead. **Do not close
it by widening the constructor to take the arguments too** — that hands `CodeRef::new(m, n)` back to
the client and re-opens issue #42's transposition. #44 says so.

**Four documents scoped that hazard to templates for one round**, because the round that found it
found it on the create side. `exercise_args` returns a pair too. When a hazard comes from a shape,
check every function that has the shape.

**What survives of #42 is not the same defect.** The same-typed pair moved from the return position
to the parameter position rather than disappearing. A caller passing `|m, n| CodeRef::new(n, m)`, or a
local helper whose parameters run the other way, still gets `ExErr::MissingModule`. That is a
deliberate act, not a transposition, and it is true of any API taking a callback. The ordinary call
is `create_args(&tpl, CodeRef::new)`, and it has nothing to transpose. **Write it that way**, and do
not word this as "the caller never writes that order" — a later review round caught exactly that
overclaim in five places.

**The two doc samples are `ignore`d.** They name `altcanton_execution::interp::Command` and
`altcanton_model::CodeRef`, and `altcanton-contract` depends on neither, so neither sample can
compile where it lives. That is why the ignored doc-test count rises by two. The `guest!` sample in
`guest.rs` is `ignore`d too, for its own reason: it names templates that crate does not define, and
its expansion resolves `crate::bindings`.

## Verified state of this branch

Measure the suite in five groups, never one command.

| Group | This branch | `main` at `69d132c` |
|---|---|---|
| non-Docker workspace | **212 passed**, 0 failed, **4 ignored** | 205, 0, 2 |
| `altcanton-store` | 13 passed | 13 |
| `altcanton-view` | 14 passed | 14 |
| `altcanton-ledger` | 6 passed | 6 |
| `just test-contracts` | 7 passed | 7 |
| `just lint` | exit 0, 7 warnings | the same 7 |

**Every row was measured in one pass at the commit this file was last edited for.** The rows used to carry
different commits, and review found the pointer stale: the workspace row had moved four times while
the sentence naming its commit had not. Re-measure the whole table rather than one row.

`just demo-layer3-up` ran and passed against two fresh databases, at the tree that became
`10ee097`. Alice witnessed 4 of 5 transactions and bob 3 of 5, bob holds no `Private`, and
both rejected `seq=4` naming the same archived contract. It was not re-run after round 10, and it
does not need to be: nothing under `altcanton-participant` or `altcanton-ledger` calls either
helper, which is grep-checked. **That is also a gap, and issue #45 carries it** — `demo_layer3.rs`
is the repo's only in-repo submitter and it still writes a code ref and a choice name by hand,
because the `disclosure` package is one guest crate rather than a library crate plus a component.

The `main` column is PR #35's own measured table, which was taken on the branch that became
`69d132c`. The ignored figure is derived rather than re-run: this branch's `altcanton_contract`
doc-tests report three ignored, of which two are the samples this branch adds, so `main` reports one
there and one in `altcanton_contract_macros`.

**The store suite needs `-- --test-threads=3`.** At default parallelism it has failed 12 of 13 with
`WaitContainer(StartupTimeout)`, which is the container flake the quirks section records, not an
assertion failure.

**The group gains exactly seven, and all seven are unit tests in `altcanton-contract`.** The two
item-5 tests in `altcanton-execution` are the same two, rewritten to call the helpers, so they move
no count. The two extra ignored tests are the two new `ignore`d doc samples.

**The unit tests exist because the only coverage was in another crate.** `cross_package.rs`
proves the helpers end to end, and it reaches them through a dev-dependency this branch's own
handover tells you not to drop. The pilot's rule is a unit test per new function, and these are two
new public functions. `create_args_hands_the_module_and_the_name_to_the_constructor_in_order` pins
the order the constructor receives, which is the order that used to be the caller's to get wrong.

**`exercise_args` needed a second test and a new choice type.** Its first test used `Bump`, which
carries no field, so it pinned nothing about the argument: **discarding `arg` and answering
`Value::Null` left the crate's suite green at 21 passed.** That was measured, not reasoned about.
`Rename { to }` now pins the argument half, and `Bump` keeps its own test for the fieldless answer.
A test written against a fieldless type tests half a function.

**Neither helper's `Err` branch had a test either, and three documents promised it.** Replacing
either `?` with `.unwrap()` left the whole workspace green. `Vast { big: i128 }` closes both:
`serde_json` rejects an `i128` outside `i64`/`u64`, which is the case both rustdocs already named.
It implements `Template` and `Choice` both, which the `Template` rustdoc says is legal, so one type
serves both helpers and the dual impl gets an example at the same time.

**Five of the seven came from a reviewer other than the author**, and each closed a documented
behaviour no test could falsify. Grep the rustdoc for what it promises and ask which test would go
red if the promise broke.

**The six `.wasm` fixtures are untouched, and that was measured rather than assumed.** Both functions
are generic and no guest calls either, so nothing is monomorphized into a guest. A same-path A/B
build of all six components — once with the two functions, once with `altcanton-contract/src/lib.rs`
restored from `69d132c` — is byte-identical on every fixture. It was re-run after round 10 changed
`create_args`' signature, and the six hashes match the same control. **The comparison was then shown able to
detect something:** changing `encode`'s `expect` string by one character in the same file moves
`counter.wasm`. Without that control the A/B proves nothing, because a build that never re-ran also
reports "identical". Both builds recompiled `altcanton-contract` and every guest; the logs say so.

**Do not rebuild the fixtures in a worktree and commit the result.** Issue #30: a fixture's bytes
carry the absolute build path, so every rebuild here differs from the committed bytes for a reason
that is not a code change.

## Evidence the tests can fail

Each sabotage was run one at a time, against **both** crates by name, with the file restored from
`HEAD` afterwards and checked byte-identical. **Every cell below was re-read at this commit by one
recipe**, `just sabotage`, because a reading taken by hand goes stale the moment a test is added.
The suite holds seven `create_args`/`exercise_args` tests in `altcanton-contract` and two in
`altcanton-execution`. **The crates are discovered too, not just the targets** — a helper test in a
new crate would otherwise sit outside a table that still read as complete, which is the shape issue
#45 will create the moment `disclosure` is split.

| Sabotage | `altcanton-contract` | `altcanton-execution` |
|---|---|---|
| Hand `T::NAME`, `T::MODULE` to the constructor in `create_args` | 2 red: `create_args_hands_the_module_and_the_name_to_the_constructor_in_order`, `each_helper_reads_its_own_traits_name_on_a_type_implementing_both` | 1 red: `a_client_builds_a_create_command_from_the_template_type` |
| Discard `arg` in `exercise_args`, answer `Value::Null` | 2 red: `exercise_args_reads_the_choice_name_and_the_argument_from_the_choice_type`, `exercise_args_returns_the_serialization_error_rather_than_panicking` | 1 red: `a_client_builds_an_exercise_command_from_the_choice_type` |
| Read `<C as Choice>::Tpl::NAME` in `exercise_args` | 3 red: `each_helper_reads_its_own_traits_name_on_a_type_implementing_both`, `exercise_args_answers_null_for_a_fieldless_choice`, `exercise_args_reads_the_choice_name_and_the_argument_from_the_choice_type` | 1 red: `a_client_builds_an_exercise_command_from_the_choice_type` |
| Replace `create_args`' `?` with `.unwrap()` | 2 red: `create_args_does_not_call_the_constructor_when_serialization_fails`, `create_args_returns_the_serialization_error_rather_than_panicking` | 0 |
| Replace `exercise_args`' `?` with `.unwrap()` | 1 red: `exercise_args_returns_the_serialization_error_rather_than_panicking` | 0 |

**Each of the nine helper tests is reddened by at least one sabotage, and no sabotage reddens all
nine.** That is what naming the tests buys: a count alone shows neither. The rows above are the
recipe's own output, pasted whole. It prints markdown for that reason: an earlier form printed a
different shape from the table, so a reader had to hand-transcribe, which is the staleness the
recipe exists to prevent.

**The output is deterministic, and that took two fixes.** libtest reports failures in completion
order, which varies run to run under parallelism, so the names came out in a different order each
time and every re-run diffed against the committed table for no reason. The recipe sorts them, under
`LC_ALL=C` so a developer's UTF-8 locale and a CI container's C locale agree. Measured: five runs of
one row gave **four distinct outputs** unsorted and one sorted.

**Determinism is not correctness, and checking one for the other proved nothing.** The first sort
fix also rewrote the name-cleaning `sed` with `\|`, a GNU extension BSD sed takes literally, so every
name kept its ` ---` separator. The committed table was checked against a fresh run and matched —
because both came from the same broken pipeline. **Two outputs of one process agreeing is not
evidence.** The recipe uses `sed -E`, which both seds support.

**`just sabotage` produces this table. Re-run it whenever you add a test; do not edit a cell.** The
recipe applies each sabotage, prints the failing test names per crate, and restores the file. It
refuses to start when `lib.rs` has uncommitted changes, because it restores with `git checkout`.

**A `0` in that output means every test passed, never that nothing was measured.** Eight ways it
could have lied were found by review over four rounds and closed, and each guard was made to fire
before it was trusted. The recipe's own header lists the same eight:

- A sabotage whose pattern matches nothing is a no-op. `sed` exits 0 on no match, so the recipe
  fails when the file did not change.
- A pattern that drifts onto a `///` line changes the file without sabotaging anything — both
  helpers' rustdoc quotes their shapes. The recipe requires a changed line that is code.
- A sabotage that does not build used to print `0`, the same as full coverage loss. It prints
  `did not build`, and the probe's own error goes to stderr — a lock conflict and a type error must
  not read the same in a table.
- A run that fails without naming a test — an abort, a `process::exit`, a harness error — used to
  print `0` too. It says so with the exit status. **It says so even when another target did name a
  failing test**, which would otherwise read as a complete measurement: a target that aborts prints
  `error: test failed` with no `test result: FAILED` of its own, and the recipe compares those two
  counts.
- `cargo test` stops at the first failing target, so a failure in `tests/compile_fail.rs` never
  reached a cell. Every run passes `--no-fail-fast`. Measured: with both targets failing, the plain
  form reports two and `--no-fail-fast` reports three.
- **The recipe exits non-zero when any cell is not a count**, so a scripted freshness check can
  tell an unmeasured row from a measured one without parsing the table.
- The crates and the test targets were both pinned, so a helper assertion added elsewhere would
  never reach a cell. Both are discovered now, over `src`, `tests` and `examples`. A crate whose
  only helper use is an example gets a cell reading `no test names a helper` — a reading, not a
  silence, and the state issue #45 describes. Target discovery looks only at `*.rs` at depth 1: a
  recursive grep would turn `tests/common/mod.rs` into `--test mod`, which is not a target.
- A crate that names a helper through a path that is not a target used to fall through to an
  unfiltered run of every target in it, so its container-flaky ones reported as reds attributed to
  the sabotage. The recipe refuses and names the file.

Three readings in this section were wrong before the recipe existed. Two were taken with
`cargo test -p altcanton-contract` alone — **a workspace run does not save you, because it stops at
the first failing target**. The third was correct when taken and stale two commits later, in the
table built to stop exactly that. A table typed by hand is prose in a grid.

The fixture A/B carries its own control, described above.

## Decisions taken while the pilot slept

The pilot asked for the follow-up to be verified and built autonomously. Everything below is a call
made without them.

1. **The WIP plan's document list was two entries short, and both were found by grep rather than by
   reading it.** It named one subsection of `docs/contract-language.md`. Two more places named the
   constructors: the paragraph about a component forgetting a template, and the "update this document
   when" checklist, which pointed at `interp.rs` for a helper that no longer lives there. **This is
   the fourth plan in a row whose document references were stale.** Grep for every renamed symbol
   before trusting a plan's list.
2. **Issue #42 was filed, then closed by fixing it.** The pilot's rule is to close a conceded gap,
   not accept it. Nine self-read rounds concluded it could not be closed and filed the issue
   instead. Round 10, an independent review, showed it could. The fix is in the branch and the
   issue is closed.
3. **`exercise_args` keeps a plain tuple and `create_args` does not.** The asymmetry is deliberate.
   A swap hazard needs two adjacent values of the same type, and `exercise_args` returns a
   `&'static str` beside a `serde_json::Value`. There is nothing to reorder, so it takes no
   constructor.
4. **The Layer 3 demo was run.** It touches nothing this branch changes, and it is the repo's
   convention before a merge.
5. **Two unit tests were added, against this branch's own first claim.** The branch shipped as "no
   test is added", justified by the behaviour being unchanged. Review round 9 overruled that: the
   *functions* are new in `altcanton-contract`, and their only coverage sat behind a dev-dependency
   this same document tells you not to drop.
6. **Issue #40 was retitled.** Its title named `Command::exercise`, which this branch deletes. The
   hazard is unchanged, so the issue stays open under the current symbol's name.

## Review rounds

Copilot review is not enabled on this repo and the repo has no CI. **Twenty-six rounds ran. Ten were
self-reads — rounds 1 to 9 and 11 — and sixteen were run by a different reviewer: 10, and 12 to
26.** Twenty-five of the twenty-six found something; round 5 found nothing.

**Every one of the sixteen outside rounds found something no self-read had.** That is the number worth
carrying. The self-reads found wording. The outside rounds found the design gap, all three wrong
measurements, the unnamed hazard, every untestable promise, and the one library defect. **Five of the seven tests
this branch adds came from an outside round, not from the author.**

| Round | Reader | What it found | Commit |
|---|---|---|---|
| 1 | self | Four wording defects, including a summary line contradicting its own next sentence | `0bb0b10` |
| 2 | self | Two claims about runtime behaviour nobody had run | `f695763` |
| 3 | self | A rustdoc paragraph narrating a past pull request | `62ddd8c` |
| 4 | self | "choice" used in its everyday sense in a document where it is a domain term | `62ddd8c` |
| 5 | self | Nothing. Sentence length checked against the house rule and left alone | — |
| 6 | self | A wrong reason given for why the `guest!` doc sample is ignored | `9b06d0b` |
| 7 | self | `exercise_args` documented no failure case while `create_args` did | `4c28f8d` |
| 8 | self | Issue #40's title named a symbol this branch deletes | issue edit |
| 9 | self | Two new public functions with no test in their own crate | `5149a19` |
| 10 | **other** | **The swap hazard was closable all along.** Nine rounds said it was not | `063b2eb` |
| 11 | self | Three claims round 10's own fix left stale, including a comment on the wrong return shape | `7e44c95` |
| 12 | **other** | **Round 10's own fix was overclaimed in five places**, plus two markdown defects | `89e9fe3` |
| 13 | **other** | **A sabotage reading was measured in one crate and stated as exclusive.** Plus the spec still describing the rejected return shape | `eba253c` |
| 14 | **other** | **A mis-pairing hazard the deleted constructors did not have, named by no document** | `55efc50` |
| 15 | **other** | **`exercise_args`' argument half had a test that could not fail**, and round 14's hazard applies to it too | `1ba7eca` |
| 16 | **other** | **Both helpers' `Err` branch had no test**, and round 15's own fix left three sabotage readings stale | `ea87f24` |
| 17 | **other** | Four counts in this section contradicting each other, and a rustdoc naming a deleted symbol | `295955d` |
| 18 | **other** | **A sabotage row stale two commits after it was written**, and a dual impl claiming coverage no test gave | `efbc629` |
| 19 | **other** | **The table said to run a script the repo did not contain.** Plus: the helpers have no non-test caller | `d7a4ad7` |
| 20 | **other** | **Three ways the new recipe could report `0` for a measurement that never happened** | `25a5097` |
| 21 | **other** | **Three more of them**, plus a stale commit pointer under the verified-state table | `4d7958d` |
| 22 | **other** | **Six more**, including a recipe whose output no reader could paste into the table it fed | `73a2040` |
| 23 | **other** | **The recipe's output was nondeterministic**, so every re-run diffed against the table for no reason | `7032e82` |
| 24 | **other** | **Round 23's own fix used GNU-only `sed` and corrupted every name in the committed table** | `f254293` |
| 25 | **other** | **`create_args` ran the caller's constructor when serialization failed** | `1e51929` |
| 26 | **other** | **A crate the recipe could not pin fell through to measuring every target in it** | below |

**Rounds 13 and 16 and 18 to 21 are one chain, and it is the most instructive thing here.** Round 13
found a reading taken in one crate. Round 16 built a table so readings would stop going stale. Round
18 found a row of that table stale. Round 19 found the script the table claimed to come from was not
in the repo. Round 20 found that script, once written, could report `0` three ways when nothing had
been measured. Round 21 found three more, and a stale commit pointer under the other table.
Round 22 found the recipe's header still claiming three guards where six stood, a target
discovery that would break on a `tests/common/mod.rs`, and — the one that matters —
**a recipe whose output no reader could paste into the table it fed**, because it printed a
different shape. It prints markdown now, and the table above is its output pasted whole. Round 23
then found that markdown **nondeterministic**: libtest reports failures in completion order, so
every re-run diffed against the committed table for no reason. Round 24 then found that round 23's
own fix used a GNU-only `sed` alternation, which BSD sed takes literally, so **every name in the
committed table kept a ` ---` separator** — and the check that the table matched a fresh run had
passed, because both sides came from the same broken pipeline.
**Nine fixes, each correct, each moving the same defect one level down.** The apparatus has taken
more review rounds than the change it measures. **Every name in the table is now checked against
`cargo test -- --list`, not against the recipe that printed it.** A measurement apparatus
needs the same scrutiny as the thing it measures, and it does not get that for free by being an
apparatus. **Six guards now stand between a `0` and a reader**, and each was made to fire before it
was trusted.

**Round 25 found a defect in the library, after nine rounds of finding them only in the apparatus.**
`create_args` built its tuple as `(code_ref(…), to_value(tpl)?)`, and a tuple evaluates left to
right, so a caller's constructor ran before the `?` could return. A constructor with a side effect —
interning the code ref, bumping a metric — fired for a command the caller never received. The fix is
free: serialize first. **Nine rounds spent on the measuring apparatus did not stop the next round
finding something in the thing measured.** Do not read a long apparatus chain as evidence the code
is settled.

**Round 19 found the deliverable's real gap, and it took nineteen rounds to surface.** The helpers
exist so a submitter never writes a code ref or a choice name as a string, and **the repo's only
in-repo submitter still writes both by hand**. `demo_layer3.rs` cannot use them: they need the
template and choice types, and `disclosure` is one guest crate rather than a library crate plus a
component. Issue #45 carries the split. Everything before round 19 reviewed the change against
itself; this round asked what the change was *for* and checked whether anything used it.

**Round 18 is the sharpest small one.** Round 16 built the sabotage table precisely because prose
readings kept going stale, and round 18 found one of its rows stale two commits later — the row's
own sabotage had started reddening a test round 16 itself added. **A table typed by hand is prose
in a grid.** The cells now come from one script.

**Round 10 is the one worth carrying.** Nine self-read rounds accepted a premise none of them
tested: that `altcanton-contract` cannot close the swap hazard, because it cannot build a `CodeRef`.
The premise is true and the conclusion does not follow. The crate cannot *build* a `CodeRef`, but it
can *call* one, so `create_args` takes the constructor as an argument. Each round instead polished
the prose describing the gap, until four documents and an issue all asserted an impossibility, and
one of them told the next reader not to try. **A self-read round inherits its own earlier round's
premises.** That is what an outside reviewer is for.

**Round 2 is the other one worth carrying.** Issue #42 was filed stating an error message derived by
reasoning, and the reasoning was wrong. The interpreter resolves the module before any guest runs,
so a swapped code ref never reaches a precondition. A throwaway test that panics with the real error
took two minutes and corrected four documents at once.

### The three patterns the outside rounds kept finding

**A claim repeated in several documents is not evidence.** Round 12 found "the caller never writes
that order" standing in five places when the pair had only moved to the parameter position. Round 13
found the cross-package spec still describing a return shape round 10 had replaced. Round 14 found
every document scoping a hazard to templates when it applies to choices too. Round 17 found four
counts in this very section disagreeing with each other and with its own table. **When a sentence
appears in five files, none of the five is evidence for it** — go read the code.

**A promise in a rustdoc needs a test that goes red when the promise breaks.** Round 15 found
`exercise_args`' argument half pinned by a fieldless choice, so discarding the argument left the
suite green. Round 16 found neither helper's `Err` branch tested, though three documents promise they
return rather than panic; replacing either `?` with `.unwrap()` left the whole workspace green.
**Grep the rustdoc for what it promises and ask which test would go red.**

**A measured count goes stale the moment a test is added.** Round 13 found a sabotage reading taken
in one crate of two. Round 16 found three readings stale after round 15 added a test — one of them
wrong in exactly the way round 13 had called out, four lines below this document's own warning
against it. **Round 18 then found a row of the table built to stop that, stale two commits after it
was written**, because the table's cells were still typed by hand. **Round 19 found the fix for
that unreproducible**: the document said to run a script the repo did not contain. `just sabotage`
is that script now. Re-run it when you add a test; do not edit a cell.

## Repo facts worth knowing before you touch anything

- **No CI exists.** No `.github/workflows`, and `gh pr checks` reports nothing. Every quality claim
  rests on a local run whose output you paste.
- **A test that asserts the transaction tree does not assert the ledger would accept it.** Run
  `altcanton_validation::validate` over what the interpreter produced, as
  `crates/altcanton-execution/tests/validation.rs` does. The cross-package suite went four review
  rounds asserting shape alone while its flagship example built an unauthorized transaction.
- **The guest example crates pin their own `Cargo.lock`**, so `token-lib` resolves `serde_json`
  1.0.151 standalone while the workspace resolves 1.0.150 for the same crate as a dev-dependency.
  No behavioural difference for these types, but it is real skew across the boundary that
  dev-dependency creates.
- **`cargo clippy --workspace` does not reach the example crates**, because they sit outside the
  workspace. Three unused imports shipped through that gap. `just lint` now runs clippy in each of the
  seven example crates as well, and all seven are clean.
- **The toolchain is pinned** to `1.97.1` in `rust-toolchain.toml`, which also declares the
  `wasm32-wasip1` target. Bump it deliberately, in its own commit.
- **Keep `rust-src` out of the components list.** It changes the emitted `.wasm` bytes, because rustc
  then embeds a local sysroot path instead of the remapped `/rustc/<hash>/` form. Issue #30 carries
  the measurement. A developer who adds it locally silently changes the fixtures they build.
- **`altcanton-contract` is a path dependency of every guest crate**, so editing it *can* change all
  six `.wasm` fixtures, even for a guest whose own source never changed. It does not always. Adding a
  generic function no guest calls emits nothing into any guest, measured on this branch. Run a
  same-path A/B rather than assuming either way.
- **Never run `cargo clippy --fix` on `altcanton-contract`.** It rewrites `guest!`'s
  `crate::bindings` to `$crate::bindings`, which breaks every guest.
- **A green `cargo test -p altcanton-contract` does not prove the macro compiles in a guest.** The
  `bindings` module it expands against is a hand-written stand-in. Only `just build-contracts` catches
  drift from wit-bindgen's real output.
- **There are now six committed fixtures**, not four. `token.wasm` and `market.wasm` joined them.
- **`guest!`'s rejections are tested.** `crates/altcanton-contract/tests/ui/` holds one case per rejection, several rejections needing more than one, and
  all of them share one `#[test]`, so adding a case moves no count. Regenerate expected output with
  `TRYBUILD=overwrite cargo test -p altcanton-contract --test compile_fail`, and **read the diff**.
- **The Layer 3 guide's Cypher has one source**, `crates/altcanton-participant/examples/guide/*.cypher`.
  The doc quotes it and `tests/guide_queries.rs` fails when the two drift.
- **`cargo fmt --all --check` is not a gate**, and chasing its count is a mistake. Never reformat an
  existing line, and write a new line in the style of the file it joins.

## The measurement discipline that keeps paying

- **A test that cannot fail proves nothing, so prove it fails.** Every assertion PR #35 added was
  proved able to fail, one at a time, with the source restored and checked byte-identical afterwards.
  Guard removal turns exactly its own ui case red. Sabotaging `Mint` to create a `Listing` fails the
  create-direction test **on the code ref while the call still succeeds**, which is why the assertion
  had to be the routing one.
- **A reviewer who shares your premises cannot test them.** Nine self-read rounds on this branch
  polished the description of a gap that a tenth round, run by someone else, closed in one edit.
  Each round checked what the last round changed and never re-asked whether the premise underneath
  was true. **Sixteen outside rounds ran here and all sixteen found something ten self-reads had not**,
  so one outside round is the floor, not the target. Keep asking for them while they keep finding.
- **Do not state an error message you have not seen.** Issue #42 was filed saying a swapped code ref
  gives `Precondition on Token#token failed: unknown template`. Running it gives
  `ExErr::MissingModule("Token")`: the interpreter resolves the module before any guest runs, so no
  precondition executes. The reasoning was plausible and the message was wrong. A throwaway test
  that panics with the real error takes two minutes.
- **A `0` from a measurement script must mean "measured, found nothing", never "did not measure".**
  `just sabotage` could report `0` **six** ways without measuring anything. All six are closed, each
  guard was made to fire before it was trusted, and the recipe's own header lists them.
- **A measurement's output must be deterministic, or every re-run is a false signal.** The same
  recipe printed failing test names in libtest's completion order, which varies under parallelism:
  five runs of one row gave four distinct outputs. It sorts them now. A reader told to diff against
  a committed table cannot use a reading that changes on its own.
- **Do not check a generated artifact against the generator that produced it.** The sabotage table
  was verified by regenerating it and diffing: it matched, and both sides carried the same corrupted
  names. Check a generated artifact against what it claims about the world — here, against the test
  names `cargo test` prints.
- **A comparison needs a control that says it can detect anything.** This branch's fixture A/B
  reported "identical", which is also what a build that never re-ran reports. A one-character change
  to `encode` in the same file moves `counter.wasm`, and that is the reading that makes the A/B mean
  something.
- **Never append a command after the one being measured.** `just build-contracts > log 2>&1; echo
  "EXIT=$?"` reports success whatever the recipe does.
- **An unchanged hash has two causes.** The build produced the same bytes, or the build never ran.
  Read the build log before reading the hash.
- **Conformance cannot detect a changed guest.** It re-runs the same fixture and compares the result
  against itself, so both sides change together.
- **State a measured number with the commit it was measured at.**
- **Verify a plan against the code before executing it.** PR #35's plan was converged and carefully
  written, and it still carried four defects, all introduced by merges that landed after it. This
  branch's own handover note was two documents short. **Grep for every renamed symbol** rather than
  trusting a plan's list of documents.

## Environment quirks on this machine

- **The `dlc-attestor-stack` compose project was deleted by the pilot on 2026-08-21.** While it was
  cycling, the Docker suites failed with `WaitContainer(StartupTimeout)` — not assertion failures.
  Removing it made them pass at default parallelism.
- **The store and view suites start one Neo4j container per test.** Thirteen tests, thirteen
  containers, all booting at once at 80–120% CPU each. That survives an idle machine and fails on a
  busy one. `-- --test-threads=3` is the reliable fallback. This is a latent flake with no issue yet.
  **It fired again on 2026-08-22**, on an idle machine with no other containers running: 12 of 13
  failed with `WaitContainer(StartupTimeout)` and the same command at three threads passed 13. Use
  three threads by default rather than treating the fallback as exceptional.
- **A `cd` inside a `just` recipe can leak into the next shell command.** Use `git -C <path>` or
  absolute paths after running one.
- A stray `crates/altcanton-execution/src/bindings.rs` appears when cargo-component resolves the host
  crate. `.gitignore` names that one path, because every real guest's `src/bindings.rs` is committed.
- `sleep` in a foreground Bash call is blocked. Use `run_in_background`, or an `until` loop.
- The Layer 3 demo leaves two Neo4j containers and a guide server on port 8474 running by design.
  `pkill -f demo_layer3` then `just neo4j-layer3-stop` clears both. Its container names and host ports
  are fixed, so two sessions cannot run it at once.
- **`just demo-layer3` appends to those databases.** `bootstrap()` only creates constraints and never
  clears data, so restart the containers for a clean run.

## Decisions the pilot took, so do not re-open them

- **Do item 4 properly, both directions, with the shared library crate.**
- **Split only the package that gets imported.** `counter`, `iou`, `disclosure` and `probes` keep
  their single-crate shape.
- **Guard 4 stays a type check.** A key check accepts a program where two Rust types share a `MODULE`
  and a `NAME`. `tests/ui/guard4_twin_type.rs` is that program.
- **`trybuild` over a hand-rolled compile-fail harness**, taken after the toolchain was pinned.
- **Pin the toolchain to an exact version**, and keep `rust-toolchain.toml` the complete description
  of the build compiler.

## Open issues

- **#30** — `.wasm` fixtures depend on the absolute build path *and* on the installed rustup component
  set. Six fixtures now, so slightly worse. Not a blocker.
- **#34** — cross-package contract id derivation was never examined. Filed by PR #35, and linked
  from the spec's §12.
- **#38** — `module!` is self-declared, so a crate writing `module!("token")` is part of package
  `token` to the compiler and may define choices on its templates. Until PR #35 the orphan rule
  made that impossible; the marker change removes the restriction on purpose, because it is what lets
  a component serve a library crate's templates. The guards enforce consistency within a declaration,
  not authority over a package name. Same root cause as #37.
- **#41** — two components can carry divergent copies of one library crate. Rebuilding only the
  importer is **silent**: serde ignores unknown fields, so the defining component computes party sets
  from a stale payload shape and nothing errors. The split is what creates two copies.
- **#44** — a client can cross the two parts either helper returns: one template's code ref with
  another's arguments, or one choice's name with another's argument. Filed by this branch, and it is
  what returning a pair costs. It fails hard and names the missing field, but the message blames the
  defining package. Two structurally compatible payloads make it silent.
- **#45** — the helpers have no non-test caller. `demo_layer3.rs` still hand-writes
  `CodeRef::new("disclosure", "Shared")` and `choice: "Reveal".into()`, which is the hazard §14 item
  5 exists to remove. It cannot use them until `disclosure` is split into a library crate and a
  component, the way `token` was. Filed by this branch. **A reader who copies the demo copies the
  hazard**, so `docs/contract-language.md` now says to copy its own section instead.
- **#40** — `exercise_args` drops `C::Tpl`, so nothing ties the target contract to the choice.
  It fails loudly today and stops doing so once two packages declare a choice with one name and
  compatible arguments. The hazard moved from `Command::exercise` with the helper.
- **#39** — nothing checks that a component lists every template its library crate defines. Add one to
  `token-lib` and forget it in `token`, and everything compiles and stays green.
- **#37** — nothing ties a registered module id to the package its component serves. A swapped path
  or a copy-pasted `module!` starts cleanly and turns a deployment fault into a contract-logic
  rejection. PR #35 closed the two neighbouring cases — a module registered twice, and one not
  registered at all — and this is the third. Closing it needs a WIT export naming a component's
  package, so it is not a small change.
- **#36** — a non-finite `f64` becomes `null` on the way to the ledger, and the failure is reported as
  a precondition fault, blaming the contract author. Found while reviewing PR #35's typed command
  constructors: two of the three failure modes their documentation named turned out not to be
  failures at all. The coercion predates that work and applies equally to the untyped path.

## Housekeeping

- This work is on `refactor/create-args-in-contract`, branched from `69d132c`, in the worktree
  `.claude/worktrees/item5-helper`. Delete both after merging.
- `.claude/worktrees/spike+cross-package` is gone. PR #35's handover asked for that.

## Artifacts

- **This branch has no spec and no plan of its own.** It is a follow-up to PR #35, and the argument
  for it is one sentence of the codegen spec's §14 item 5.
- PR #35: `docs/superpowers/specs/2026-08-21-altcanton-cross-package-design.md` and
  `docs/superpowers/plans/2026-08-21-altcanton-cross-package.md`. §9 of the spec now says both
  internal edges are dev-only.
- Sub-project 4: `docs/superpowers/specs/2026-08-21-altcanton-error-channel-design.md` and its plan
- Sub-project 3: `docs/superpowers/specs/2026-08-21-altcanton-template-identity-design.md` and its plan
- Sub-project 2: `docs/superpowers/specs/2026-08-20-altcanton-typed-code-ref-design.md` and its plan
- Sub-project 1, whose §14 holds the remaining backlog:
  `docs/superpowers/specs/2026-08-20-altcanton-guest-dispatch-codegen-design.md`
- Contract-author reference: `docs/contract-language.md`
