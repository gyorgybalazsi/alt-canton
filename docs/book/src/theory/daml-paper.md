# How the contract language meets the Daml paper

Daml's designers set out what a smart contract language for multi-party workflows has to guarantee in *Daml: A Smart Contract Language for Securely Automating Real-World Multi-Party Business Workflows* (Bernauer et al., [arXiv:2303.03749](https://arxiv.org/abs/2303.03749)). Its §2 introduces the language by example, §3 defines Daml-LF's semantics (§3.3 serializable types, §3.4 the update semantics, §3.5 Turing completeness, §3.6 the authorization rules), and §4 describes the compiler (§4.1) and the runtime that enforces the rules (§4.2). This chapter takes each of the paper's requirements in turn and says where alt-canton enforces it, and at which stage.

We compared the contract language with the paper on 2026-12-03. The comparison found three gaps: a fetch needed no stakeholder's authority, a template had no implicit `Archive` choice, and authorization was judged only after a whole body had run. All three are now closed the way Daml and Canton close them, by [#246](https://github.com/gyorgybalazsi/alt-canton/pull/246) and [#247](https://github.com/gyorgybalazsi/alt-canton/pull/247). The [design note](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-12-04-altcanton-daml-lf-authorization-gaps-design.md) gives the reasons.

## The four stages

A requirement can be enforced at four points, from the author's desk to a stranger's participant:

| Stage | Where | Who it binds |
|---|---|---|
| **Compile time** | `#[template]`, `#[choice]`, `#[derive(Payload)]` and `guest!` in [`altcanton-contract`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-contract/src/guest.rs) and [`altcanton-contract-macros`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-contract-macros/src/author.rs) | An author who uses the macros |
| **Load time** | [`altcanton-execution::admission`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-execution/src/admission.rs) and the registry's module check in [`host.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-execution/src/host.rs) | Every component a participant loads, whoever built it |
| **Run time** | The interpreter in [`interp.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-execution/src/interp.rs), the host's import checks in [`wire.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-execution/src/wire.rs), and the per-transaction limits in [`limits.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-execution/src/limits.rs) | Every run, the submitter's and each confirmer's |
| **Confirmation** | §9's checks on each participant, in [Life of a transaction](../architecture/transaction-lifecycle.md) | Every participant that receives a view |

The compile-time stage is a convenience. A guest written without the macros, as the ones in `adversarial-guests/` are on purpose, escapes it, so nothing the ledger relies on rests on it alone. The later stages are the guarantee: a participant re-runs every view it receives with its own interpreter, so a rule the interpreter checks holds for every transaction that participant accepts.

## The requirements

| Requirement | Compile time | Load time | Run time | Confirmation |
|---|---|---|---|---|
| Authorization of create, exercise and fetch | | | ✓ | ✓ (checks 3, 5, 6) |
| Informees | | | ✓ (decomposition) | ✓ (check 7) |
| Active contract of the claimed template | | | ✓ | ✓ (checks 3 and 4) |
| `ensure` as a precondition | | | ✓ | ✓ (check 3) |
| Non-empty signatories and controllers | ✓ | | ✓ | ✓ (check 3) |
| Arguments that are data only | ✓ | ✓ | ✓ | ✓ |
| The implicit `Archive` choice | ✓ | | | |
| Content-addressed packages and vetting | | ✓ | ✓ | ✓ (vetting check, check 2, input check) |
| Reproducible builds | | | | (when a package is vetted, not per view) |
| Fuel metering | | ✓ | ✓ | ✓ (check 3) |
| Determinism | | ✓ | ✓ | ✓ (check 3) |

### Authorization of create, exercise and fetch

The paper's §3.6 defines authorization on the finished transaction, and Canton follows the same rules: a create needs the authority of every signatory of the new contract; an exercise needs the authority of every actor, the choice's controllers; a fetch needs the authority of at least one stakeholder of the fetched contract: `A ∩ (S ∪ O) ≠ {}`, with `A` the authorizers and `S` and `O` the contract's signatories and observers. The authority available to an action is the submitters' at the root, and inside a choice body the exercised contract's signatories and the choice's actors, and nothing inherited from further up. The paper calls this delegation that is "not transitive" and explains it as a deliberate choice: a choice body's authority depends only on the template, never on who called it. We call it the one-level rule. §4.2 adds that the runtime checks these rules "on the fly", and fails an exercise, fetch or create without the required authority "before it starts to evaluate the associated smart contract", so that a failed `assert` or `ensure` cannot leak information to the submitter through its error message.

- **Run time.** The interpreter carries each body's authorization context and checks as it goes, as Canton's engine does. `do_create` checks a create once its signatories are known, `run_exercise` checks an exercise once its controllers are known and **before its body runs**, and `do_fetch` sets a fetch's actors to the context's parties that are stakeholders of the target and rejects an empty set. A submitter without the authority therefore never sees what a body's asserts would say. Layer 1's [`authorization.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-validation/src/authorization.rs) judges the finished tree once more by the same rules.
- **Confirmation.** Check 3, conformance, re-runs each view's core with that interpreter, with the top's required authorizers as its root context, so every edge inside a view is authorized or the view is rejected. Check 5 requires every required authorizer of a root view to be a submitter. Check 6 holds Canton's gap rule for a top view whose parent this participant did not receive: none of its required authorizers may be hosted here.

An authorization failure fails the whole command even when a body catches the `Err` it returned, so a body cannot try an action and carry on without it.

### Informees

The paper does not define informees formally. Its §2 states the rule they rest on: observers are notified when a contract is created or archived, signatories are notified too, choice observers whenever the choice is exercised, and in general "a party is notified whenever their authority is used". Canton's ledger model makes that precise, and alt-canton follows it: a create's stakeholders; an exercise's target signatories, actors and choice observers, with the target's observers too when the exercise is consuming; a fetch's target signatories and actors. The interpreter records what they depend on, each action's actors and choice observers. When the submitter's participant splits the finished transaction into views, [`projection.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-validation/src/projection.rs) computes the informees in one place, `action_informees`, which both the submitter's decomposition into views and the recipient's check 7 reach through `action_roles`. At confirmation, check 7 recomputes a view's informees and their roles from its core and inputs and compares them with what the view declares. Observers and choice observers widen who sees an action; they grant no authority.

### Acting only on an active contract of the claimed template

In the paper's §3.4 semantics, an exercise and a fetch first look up the target and check that it is active and of the template the expression names; a consuming exercise marks its target archived before its body runs, and a create picks a fresh contract id.

- **Run time.** The interpreter resolves a target from the contracts created earlier in the transaction or from the store, and compares the template it finds with the one the command, the nested exercise or the typed `fetch` claims. A consuming exercise is recorded as consuming its target, and a contract id is derived from the create's node seed, so it is fresh by construction.
- **Activeness.** The interpreter does not judge it. Layer 1's [`consistency.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-validation/src/consistency.rs) does on the submitter's side, tracking the contracts the transaction itself creates and consumes, and at confirmation check 4 judges every view against the participant's own store, and once more across all the views of a request.

### `ensure` as a precondition

In the paper's create semantics (§3.4), the runtime evaluates the template's `ensure` predicate on the argument and requires it to be true before it creates anything. Here it is the template's `precond`, written `ensure(..)` in `#[template]`, a pure function of the contract's data. `do_create` evaluates it before it records the create, and a failure rejects the transaction. At confirmation, conformance re-runs the create, so a create whose precondition fails cannot pass check 3. As in Daml, the precondition is checked on create only, not on exercise or fetch.

### Non-empty signatories and controllers

The paper's §2 speaks of the "non-empty set of signatories" whose authority creating or archiving a contract needs. It says nothing explicit about controllers, but a choice with no controller could be exercised with nobody's authority, so we require one too, as Canton does. At compile time `#[template]` refuses a template without `signatory(..)`, and `#[choice]` refuses an empty `controller(..)`; a choice that writes `fn controllers` by hand gets no such check. At run time `required_parties` rejects an empty signatory or controller set, naming the export and the code ref, for every guest, macros or not. Observers and choice observers may be empty.

### Arguments that are data only

A contract's arguments and a choice's arguments must be values that can be stored, sent and compared: no functions and no references into a running program. Daml-LF calls these serializable types (§3.3): "first-order data, free of computation". Contract and choice arguments and choice results must be serializable, so that all the logic of a contract is in its definition, never in its arguments; otherwise a controller could pass in code that runs with the signatories' authority. alt-canton applies the same rule to arguments and choice results. Here a payload is a value from a fixed set of kinds: unit, `bool`, `Int`, `Numeric<S>`, text, timestamp, date, party, contract id, and lists, options, maps, records, enums and variants of them.

- **Compile time.** `#[derive(Payload)]` accepts only those kinds, and a float, a `u64` or a `HashMap` field does not compile.
- **Load time.** The [WIT](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-execution/wit/contract.wit) types every payload as a value arena with no resource or function type, and admission refuses a component that imports anything else.
- **Run time.** `wire.rs` checks every payload and result a guest sends: the arena's shape, every name an identifier, depth, size and storable timestamps. The guest's own derived decode is strict, so a field the type does not have is refused.
- **Confirmation.** A peer's payload arrives as canonical bytes and is read by the strict decoder.

### The implicit `Archive` choice

The paper's §2 says every template implicitly defines a parameter-less `Archive` choice, with all signatories as controllers, that simply archives the contract. Its purpose, in the paper's words, is that "every contract instance can in principle be archived": there are no stuck contracts. `guest!` generates the same choice for every template it lists, and refuses a choice of the author's own named `Archive`. A client archives with `archive_args`, a body with `l.archive`.

This is a compile-time guarantee only. In Daml the choice is likewise generated by the compiler, which is why the paper's §3 model of Daml-LF does not mention it. The host does not require the choice, so a hand-written dispatch table can leave it out. Its signatories then can archive such a contract only through a consuming choice the template does offer, if it offers one, so such a contract can get stuck, which is what the paper's `Archive` rules out. No party gains authority from the omission: an `Archive` would need all the signatories' authority anyway. Every guest built with `guest!`, which includes every example in this repository, has the choice.

### Content-addressed packages and their vetting

The paper's §3.2 makes a Daml-LF package's identifier "a cryptographic hash of the Daml-LF code of the package, i.e., a form of content-based addressing". The paper does not discuss vetting; that is Canton's: a participant runs only packages it has vetted. Here a package id is the SHA-256 of a component's bytes.

- **Load time.** The registry hashes each component once and compiles those same bytes, and refuses a component whose `module()` export names another module than the one it is loaded as.
- **Run time.** The package id is part of every contract id the build creates, and an existing contract always runs the build it was created under, never whatever the module maps to today. A new create runs the build its submitting participant vetted most recently.
- **Confirmation.** The vetting check rejects a view whose subtree runs a package that some host of one of its informees has not vetted (`unvetted_package`), as Canton's `checkTxPackageVetting` does. Check 2 re-derives every contract id, package included, and the input check compares each input's recorded package with the participant's own.

[Smart contracts in WASM](../concepts/contracts.md#which-build-created-a-contract) and [the topology ledger](../pieces/topology.md) describe vetting in full.

### Reproducible builds

A package id says which bytes ran, but a reviewer reads source. The paper's §4.1 closes that gap by rebuilding: compiling the same Daml program with the same compiler version, single-threaded, produces the same `.dalf` file, so "every entity can simply recompile a Daml package if they do not want to trust the source of a shared .dalf file". We take the same approach: every vetting names a **source bundle**, and anyone can rebuild that bundle and check that it produces the vetted package byte for byte. `altcanton-bundle` packs and verifies bundles, and `just topology … vet` rebuilds one before it orders a vetting. CI's `fixtures` job rebuilds every guest component that names a fixture from a clean target, fails if any byte differs from the committed fixture, and packs and verifies a source bundle for each.

### Fuel metering

A validator must be able to stop a run that would not end, and every validator must stop it at the same point, or two participants would reach different verdicts on one view. The paper's §3.5 anticipates a cost model for it. Daml-LF is Turing complete, and the paper argues that totality would not help, because what matters is how long a computation takes; instead "ledger implementations may assign a cost to each Daml-LF evaluation step and use this cost model for resource management, similar to Ethereum's gas model". Fuel is that cost model. Fuel is deterministic: every participant counts the same instructions. Admission is part of it, because it refuses threads, shared memory, the async builtins and GC, each of which would let a guest wait or work outside the fuel meter. Each export call gets at most `FUEL_PER_CALL` fuel and the whole transaction at most `FUEL_PER_TRANSACTION`. A transaction also stops at `MAX_NODES` actions, an exercise depth of 100, and `MAX_MEMORY_PER_TRANSACTION` of linear memory. Past any of those limits the transaction traps. At confirmation a participant re-runs only the views it received, under one budget shared by all of them, so a participant that holds the whole transaction traps where the submitter did, and one that holds part of it re-runs less and may stay inside the budget. A submitter cannot multiply the budget by splitting the work into many views, because the budget is per envelope, not per view.

Wall time is the exception. `TRANSACTION_DEADLINE` is a backstop against a host that stalls, and because wall time differs between participants, passing it is a local fault, never a verdict.

### Determinism

Every participant that re-runs a contract must produce the same transaction, which is what lets a participant validate a view by running it again. The paper's §5 calls Daml "deterministic by construction", in contrast with Corda's contracts on the JVM. Daml gets this from the language: expressions are pure, and `Update` offers no wall clock, file, network or randomness; its `getTime` returns the transaction's ledger time ([What Daml's Update monad guarantees](update-monad.md)). Rust offers all of them, so here the sandbox provides what the language does not.

- **Load time.** Admission refuses any component that imports anything but `alt:contract/ledger`, or uses floats, SIMD, threads, GC or the component model's async builtins. The host links no WASI, so a guest built with `std` is refused.
- **Run time.** Every call gets a fresh instance, so nothing survives between calls. The party functions, the precondition and the agreement run in a pure mode in which `create`, `fetch`, `exercise` and the ledger-time calls trap. The only time a contract reads is the transaction's ledger time, which travels with the transaction.
- **Confirmation.** Conformance re-runs each view's core from the seed its view carries, at the envelope's ledger time, and requires the same result.

## Where alt-canton departs from the paper

- **No contract keys.** Daml has contract keys, which the paper mentions in §2 but leaves out of its model. alt-canton has none: we excluded them from the model at Layer 1, and no key operation exists in the `Ledger` interface.
- **Failures a body catches leave no rollback node.** Daml, outside the paper's model, can catch an exception and roll back only the effects inside the `try`, which the transaction records as a rollback node that its informees see. Daml 3.x deprecates user-defined exceptions in favour of `failWithStatus`. alt-canton has no exceptions, but a body may catch the `Err` of a failed nested `fetch` or `exercise` and carry on. The failed exercise then leaves no effect behind, neither its consumption nor its creates, and the transaction records nothing of it. A failed create and any authorization failure trap instead, so no body can catch them. A body that returns its own `Err` fails the whole transaction.
- **A create's precondition runs before its authorization check.** §4.2 says the runtime fails an action without authority before it evaluates any of the action's code. alt-canton checks an exercise before its body and a fetch before it reads, but it checks a create only after it has evaluated the template's precondition, agreement and party functions. It needs the party functions to know whom to check, and runs the precondition first because Canton's engine does: its `insertCreate` runs after Speedy has evaluated them. The paper's own create semantics in §3.4 has the same order, `ensure` (step 2) before the signatories (step 3), but §4.2 names a failed `ensure` as exactly what could leak. So a failed `ensure` message can reach a submitter who lacks a signatory's authority for the create. It speaks only of the new contract's argument, and an exercise's body, where a fetched contract's data could appear, still never runs without its authority.
- **Determinism from a sandbox, not a language.** Daml's purity is a property of its language. Ours is enforced on the compiled component when a participant loads it, which is why it binds a component nobody compiled with our macros.
- **Source-to-bytes by rebuild, not by an intermediate language.** Daml ships Daml-LF, a typed intermediate language, and its runtime decodes and type-checks a package again when it loads it (§4.2). We ship machine code, so the source bundle carries the weight that a type-checked package carries in Daml, and admission is our load-time check.

## Sources

- Bernauer et al., *Daml: A Smart Contract Language for Securely Automating Real-World Multi-Party Business Workflows*, [arXiv:2303.03749](https://arxiv.org/abs/2303.03749), read 2026-12-03 for the comparison and again 2026-12-07 for this chapter.
- The [design note](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/superpowers/specs/2026-12-04-altcanton-daml-lf-authorization-gaps-design.md) for the three gaps, which names the Canton and Daml sources it read on 2026-12-04.
- The [contract language reference](../reference/contract-language.md) for the author's full guide.
